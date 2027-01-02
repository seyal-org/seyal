//! Where the asking card's parts sit, how they are drawn, and what a screen reader is told.
//! Hit targets use the rectangles the paint uses.

use super::{
    ask::{Field, Form, Kind},
    list::Op,
    list_draw::words,
    *,
};
use crate::app::{
    appearance::ChromeColors,
    field_editor::Line,
    gpu::{UiRect, UiScene, UiShape},
    kit, scene,
    text_edit::TextEditState,
    tokens,
};

const PAD: f32 = 16.0;
const HEAD: f32 = 62.0;
const LABEL: f32 = 20.0;
const BLOCK: f32 = LABEL + kit::FIELD_HEIGHT + 10.0;
const STEP: f32 = 22.0;
const FOOT: f32 = 56.0;
/// How wide one character of the commands is drawn, in points at 13 pt.
const CELL: f32 = 7.8;
/// The most lines of the commands the box shows at once; more scroll.
const MOST_LINES: usize = 12;
/// Most choices a tray of segments holds; more are stepped through.
const SEGMENTS_MAX: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Field(usize),
    Choice(usize, usize),
    Step(usize, isize),
    Run,
    TypeIt,
}

pub(super) struct Layout {
    pub(super) card: UiRect,
    /// For each field shown: its index, its label line and its box.
    pub(super) fields: Vec<(usize, UiRect, UiRect)>,
    pub(super) code_label: UiRect,
    pub(super) code: UiRect,
    /// How many of the commands the box has room for (the last line may say "and n more").
    pub(super) lines: usize,
    /// How many characters a line of the commands takes.
    pub(super) cols: usize,
    /// The first display line shown.
    pub(super) scroll: usize,
    /// How many display lines there are in all.
    pub(super) total: usize,
    pub(super) sentence: Option<UiRect>,
    pub(super) foot: UiRect,
    pub(super) controls: Vec<(UiRect, Hit)>,
    /// How many fields fit at once.
    pub(super) fits: usize,
}

impl Layout {
    pub(super) fn for_app(app: &App) -> Option<Self> {
        let [_, _, width, height] = app.geometry().viewport;
        Self::new(
            width,
            height,
            app.workflows.form.as_ref()?,
            app.workflows.anchor,
        )
    }

    pub(super) fn new(
        width: f32,
        height: f32,
        form: &Form,
        anchor: Option<[f32; 4]>,
    ) -> Option<Self> {
        let w = (width - 32.0).clamp(0.0, 720.0);
        let (left, top) = super::list_draw::origin(width, height, w, anchor);
        let room = (height - top - 12.0).max(0.0);
        let inner_w = (w - 2.0 * PAD).max(0.0);
        // A character of the commands is about this wide (the terminal's face is a little
        // narrower); a line is cut at the width the box has, so no character is ever hidden.
        // The cells of the terminal's face the box holds; a wide character takes two.
        let cols = (((inner_w - 54.0 - 2.0) / CELL).floor().max(12.0)) as usize;
        let shown_lines = super::lines::display(form.commands_now(), cols).len();
        let said = match (&form.wrong, form.sentence()) {
            (Some((None, wrong)), _) => Some(wrong.clone()),
            (_, Some((text, _))) => Some(text),
            _ => None,
        };
        let sentence = said.is_some();
        let sentence_lines = said.as_deref().map_or(0, |text| {
            kit::wrap_lines(text, inner_w, 12.5, 4).len().max(1)
        });
        let sentence_h = if sentence {
            sentence_lines as f32 * 17.0 + 8.0
        } else {
            0.0
        };
        // Core's words on why it cannot show the commands get a line of their own.
        let note_h = if form.unavailable.is_some() {
            STEP
        } else {
            0.0
        };
        let mut fields = form.fields.len();
        let mut lines = shown_lines.clamp(1, MOST_LINES);
        let total = |fields: usize, lines: usize| {
            HEAD + fields as f32 * BLOCK
                + LABEL
                + 28.0
                + lines as f32 * STEP
                + note_h
                + sentence_h
                + FOOT
        };
        while total(fields, lines) > room {
            if lines > 2 {
                lines -= 1;
            } else if fields > 1 {
                fields -= 1;
            } else if lines > 1 {
                lines -= 1;
            } else {
                break;
            }
        }
        let height_all = total(fields, lines).min(room.max(total(fields.min(1), 1)));
        let card = [left, top, w, height_all];
        let mut y = card[1] + HEAD;
        let inner = (w - 2.0 * PAD).max(0.0);
        let first = if form.fields.len() <= fields {
            0
        } else {
            form.first.min(form.fields.len() - fields)
        };
        let mut shown = Vec::new();
        let mut controls = Vec::new();
        #[allow(clippy::needless_range_loop)]
        for index in first..(first + fields).min(form.fields.len()) {
            let label = [card[0] + PAD, y, inner, LABEL];
            let control = [card[0] + PAD, y + LABEL, inner, kit::FIELD_HEIGHT];
            let field = &form.fields[index];
            if field.kind.chosen() && field.choices.len() <= SEGMENTS_MAX {
                let count = field.choices.len().max(1) as f32;
                let each = (control[2] - 4.0) / count;
                for j in 0..field.choices.len() {
                    controls.push((
                        [
                            control[0] + 2.0 + each * j as f32,
                            control[1] + 2.0,
                            each,
                            control[3] - 4.0,
                        ],
                        Hit::Choice(index, j),
                    ));
                }
            } else if field.kind.chosen() {
                let half = control[2] * 0.5;
                controls.push((
                    [control[0], control[1], half, control[3]],
                    Hit::Step(index, -1),
                ));
                controls.push((
                    [control[0] + half, control[1], half, control[3]],
                    Hit::Step(index, 1),
                ));
            } else {
                controls.push((control, Hit::Field(index)));
            }
            shown.push((index, label, control));
            y += BLOCK;
        }
        let code_label = [card[0] + PAD, y, inner, LABEL];
        let code = [
            card[0] + PAD,
            y + LABEL,
            inner,
            lines as f32 * STEP + note_h + 16.0,
        ];
        y = code[1] + code[3] + 4.0;
        let sentence_rect = sentence.then(|| [card[0] + PAD, y + 2.0, inner, sentence_h - 4.0]);
        let foot = [card[0], card[1] + card[3] - FOOT, w, FOOT];
        let run_label = form.run_label();
        let run_w = kit::button_width(&run_label, Some("\u{21a9}"), false);
        let run = [
            foot[0] + foot[2] - PAD - run_w,
            foot[1] + (FOOT - kit::BUTTON_HEIGHT) * 0.5,
            run_w,
            kit::BUTTON_HEIGHT,
        ];
        controls.push((run, Hit::Run));
        if form.can_type {
            // The long name when it fits beside Run, the short one when it does not, else none
            // (the key and the screen reader still reach it).
            let room = run[0] - 10.0 - (card[0] + PAD);
            let chord = type_chord();
            let label = [TYPE_IT, TYPE_IT_SHORT]
                .into_iter()
                .find(|label| kit::button_width(label, Some(&chord), false) <= room);
            if let Some(label) = label {
                let wide = kit::button_width(label, Some(&chord), false);
                controls.push((
                    [run[0] - 10.0 - wide, run[1], wide, kit::BUTTON_HEIGHT],
                    Hit::TypeIt,
                ));
            }
        }
        Some(Self {
            card,
            fields: shown,
            code_label,
            code,
            lines,
            cols,
            scroll: form.scroll.min(shown_lines.saturating_sub(lines)),
            total: shown_lines,
            sentence: sentence_rect,
            foot,
            controls,
            fits: fields,
        })
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        self.controls
            .iter()
            .find(|(rect, _)| scene::contains(*rect, point))
            .map(|(_, hit)| hit.clone())
    }

    fn rect(&self, hit: &Hit) -> Option<UiRect> {
        self.controls
            .iter()
            .find(|(_, h)| h == hit)
            .map(|(r, _)| *r)
    }
}

pub(super) const TYPE_IT: &str = "Type It, Do Not Run";
const TYPE_IT_SHORT: &str = "Type It";

fn type_chord() -> String {
    kit::format_chord("alt+enter", kit::MAC)
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let Some(form) = app.workflows.form.as_ref() else {
        return;
    };
    let Some(layout) = Layout::new(width, height, form, app.workflows.anchor) else {
        return;
    };
    scene.start_overlay();
    scene.shape(UiShape {
        rect: [0.0, 0.0, width, height],
        fill: tokens::scrim(colors.dark),
        ..UiShape::default()
    });
    scene.start_popover();
    kit::popover_surface(scene, layout.card, kit::Radius::Popover, colors);
    let [x, y, w, _] = layout.card;
    let muted = tokens::text_secondary(colors.dark);
    let faint = tokens::text_tertiary(colors.dark);
    kit::glyph_tile(
        scene,
        [x + PAD, y + PAD],
        36.0,
        process_tile::TileKind::Workflow,
        None,
        kit::surface_fill(colors),
        colors,
    );
    words(
        scene,
        [x + PAD + 48.0, y + PAD - 2.0, w - 2.0 * PAD - 48.0, 22.0],
        form.name.clone(),
        colors.text,
        16.0,
        true,
    );
    let count = form.commands.as_ref().unwrap_or(&form.template).len();
    let sub = match count {
        1 => "1 step".to_owned(),
        n => format!("{n} steps, stops when one fails"),
    };
    words(
        scene,
        [x + PAD + 48.0, y + PAD + 20.0, w - 2.0 * PAD - 48.0, 18.0],
        sub,
        muted,
        12.5,
        false,
    );
    for (index, label, control) in &layout.fields {
        draw_field(app, scene, form, *index, *label, *control, &layout, colors);
    }
    let place = match (&form.pane_name, form.can_type) {
        (Some(pane), true) => format!("{}. Type It: the prompt of {pane}", form.place),
        _ => form.place.clone(),
    };
    let head = "What will run";
    words(scene, layout.code_label, head, colors.text, 12.5, true);
    words(
        scene,
        [
            layout.code_label[0] + kit::text_width_w(head, 12.5, kit::Weight::Medium) + 6.0,
            layout.code_label[1],
            layout.code_label[2],
            LABEL,
        ],
        place,
        faint,
        12.0,
        false,
    );
    draw_commands(form, scene, &layout, colors);
    if let Some(rect) = layout.sentence {
        let (text, danger) = match (&form.wrong, form.sentence()) {
            (Some((None, wrong)), _) => (wrong.clone(), true),
            (_, Some(pair)) => pair,
            _ => (String::new(), false),
        };
        let color = if danger { colors.danger } else { muted };
        for (i, line) in kit::wrap_lines(&text, rect[2], 12.5, 2)
            .into_iter()
            .enumerate()
        {
            words(
                scene,
                [rect[0], rect[1] + i as f32 * 17.0, rect[2], 17.0],
                line,
                color,
                12.5,
                false,
            );
        }
    }
    scene.shape(UiShape {
        rect: [layout.foot[0], layout.foot[1], layout.foot[2], 1.0],
        fill: tokens::popover_ring(colors.dark),
        ..UiShape::default()
    });
    super::list_draw::draw_foot(
        scene,
        layout.foot,
        &[
            ("\u{21e5}".to_owned(), "next field"),
            ("esc".to_owned(), "back"),
        ],
        colors,
    );
    if let Some(rect) = layout.rect(&Hit::TypeIt) {
        let short = rect[2] < kit::button_width(TYPE_IT, Some(&type_chord()), false) - 0.5;
        kit::pill_button(
            scene,
            rect,
            if short { TYPE_IT_SHORT } else { TYPE_IT },
            kit::ButtonKind::Secondary,
            kit::ButtonState::default(),
            Some(&type_chord()),
            colors,
        );
    }
    if let Some(rect) = layout.rect(&Hit::Run) {
        let busy = (app.workflows.busy() && !matches!(app.workflows.pending, Some((_, Op::Check))))
            || !form.readable()
            || form.starting;
        kit::pill_button(
            scene,
            rect,
            &form.run_label(),
            kit::ButtonKind::Primary,
            kit::ButtonState {
                disabled: busy,
                ..Default::default()
            },
            Some(&kit::format_chord("enter", kit::MAC)),
            colors,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_field(
    app: &App,
    scene: &mut UiScene,
    form: &Form,
    index: usize,
    label: UiRect,
    control: UiRect,
    layout: &Layout,
    colors: ChromeColors,
) {
    let field = &form.fields[index];
    let focused = form.focus == index;
    let muted = tokens::text_secondary(colors.dark);
    let name_w = kit::text_width_w(&field.name, 12.5, kit::Weight::Medium);
    words(scene, label, field.name.clone(), colors.text, 12.5, true);
    if let Some(last) = field.last.as_ref().filter(|l| !l.is_empty()) {
        words(
            scene,
            [
                label[0] + name_w + 6.0,
                label[1],
                (label[2] - name_w - 6.0).max(0.0),
                LABEL,
            ],
            format!("last time {last}"),
            muted,
            12.0,
            false,
        );
    }
    // What is wrong goes right beside the name.
    if let Some((Some(at), wrong)) = &form.wrong
        && *at == index
    {
        let w = kit::text_width(wrong, 12.0).min(label[2] * 0.6) + 4.0;
        words(
            scene,
            [label[0] + label[2] - w, label[1], w, LABEL],
            wrong.clone(),
            colors.danger,
            12.0,
            false,
        );
    }
    if field.kind.chosen() {
        draw_choice(scene, field, index, control, layout, focused, colors);
        return;
    }
    scene.shape(UiShape {
        rect: control,
        fill: tokens::field(colors.dark),
        border: if focused { colors.accent } else { [0; 4] },
        border_width: focused.then_some(2.0),
        radii: [11.0; 4],
        ..UiShape::default()
    });
    let inner = [
        control[0] + 14.0,
        control[1],
        (control[2] - 28.0).max(0.0),
        control[3],
    ];
    let shown = field.shown();
    let plain = TextEditState::default();
    let edit = if field.kind == Kind::Secret {
        &plain
    } else {
        &field.edit
    };
    let preedit = (focused && field.kind != Kind::Secret).then_some(app.preedit.as_str());
    let line = Line {
        text: &shown,
        edit,
        preedit: if focused && field.kind == Kind::Secret {
            Some("")
        } else {
            preedit
        },
    };
    line.draw(scene, inner, 13.5, field.kind.hint(), colors);
}

fn draw_choice(
    scene: &mut UiScene,
    field: &Field,
    index: usize,
    control: UiRect,
    layout: &Layout,
    focused: bool,
    colors: ChromeColors,
) {
    let titled = |c: &String| {
        if field.kind == Kind::YesNo {
            let mut chars = c.chars();
            chars.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + chars.as_str()
            })
        } else {
            text_safe::clean(c)
        }
    };
    if field.choices.len() <= SEGMENTS_MAX {
        let labels: Vec<String> = field.choices.iter().map(titled).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        kit::segmented(
            scene,
            control,
            &refs,
            field.picked(),
            kit::SegSize::Standard,
            colors,
        );
    } else {
        scene.shape(UiShape {
            rect: control,
            fill: tokens::field(colors.dark),
            radii: [11.0; 4],
            ..UiShape::default()
        });
        let text = format!(
            "\u{2039}  {}  \u{203a}   {} of {}",
            titled(&field.choices[field.picked()]),
            field.picked() + 1,
            field.choices.len()
        );
        words(
            scene,
            [control[0] + 14.0, control[1], control[2] - 28.0, control[3]],
            text,
            colors.text,
            13.5,
            false,
        );
    }
    if focused {
        kit::row_focus_ring(scene, control, colors);
    }
    let _ = (index, layout);
}

fn draw_commands(form: &Form, scene: &mut UiScene, layout: &Layout, colors: ChromeColors) {
    let [x, y, w, h] = layout.code;
    scene.shape(UiShape {
        rect: layout.code,
        fill: tokens::tray(colors.dark),
        radii: [11.0; 4],
        ..UiShape::default()
    });
    let faint = tokens::text_tertiary(colors.dark);
    let fresh = form.commands.is_some() && form.fresh;
    let lines = form.display();
    let shown = lines.iter().skip(layout.scroll).take(layout.lines);
    for (i, line) in shown.enumerate() {
        let top = y + 8.0 + i as f32 * STEP;
        if line.first {
            words(
                scene,
                [x + 14.0, top, 22.0, STEP],
                format!("{}", line.step + 1),
                faint,
                12.0,
                false,
            );
        }
        scene.text(crate::app::gpu::UiText {
            rect: [x + 40.0, top, w - 54.0, STEP],
            text: line.text.clone(),
            color: if fresh {
                colors.text
            } else {
                tokens::text_secondary(colors.dark)
            },
            size: 13.0,
            mono: true,
            must_fit: true,
            ..Default::default()
        });
    }
    // Where the box is in the commands: a bar at its right edge when there is more than it holds.
    if layout.total > layout.lines && layout.total > 0 {
        let track = [x + w - 8.0, y + 8.0, 3.0, layout.lines as f32 * STEP];
        let thumb_h = (track[3] * layout.lines as f32 / layout.total as f32).max(12.0);
        let span = track[3] - thumb_h;
        let at = span * layout.scroll as f32 / (layout.total - layout.lines).max(1) as f32;
        scene.shape(UiShape {
            rect: [track[0], track[1] + at, track[2], thumb_h],
            fill: faint,
            radii: [1.5; 4],
            ..UiShape::default()
        });
    }
    let _ = h;
    if let Some(note) = &form.unavailable {
        words(
            scene,
            [x + 14.0, y + h - STEP - 6.0, w - 28.0, STEP],
            note.clone(),
            colors.danger,
            12.0,
            false,
        );
    }
}

// What a screen reader is told.

const A11Y: u64 = cx::A11Y_CX + 0xF_0000 + 0x2000;

pub(super) fn accessible(form: &Form) -> panels::AccessiblePanel {
    let mut rows = vec![(
        A11Y,
        format!("{}. Asks for values before it runs.", form.name),
        false,
    )];
    for (i, field) in form.fields.iter().enumerate() {
        let value = match field.kind {
            // A secret is never read out, not even how long it is.
            Kind::Secret => "hidden".to_owned(),
            _ => field.value.clone(),
        };
        let last = field
            .last
            .as_ref()
            .map_or_else(String::new, |l| format!(", last time {l}"));
        let wrong = match &form.wrong {
            Some((Some(at), text)) if *at == i => format!(", problem: {text}"),
            _ => String::new(),
        };
        rows.push((
            A11Y + 0x10 + i as u64,
            format!(
                "{}, {}, {value}{last}{wrong}",
                field.name,
                kind_word(field.kind)
            ),
            form.focus == i,
        ));
    }
    for (i, command) in form.commands_now().iter().enumerate() {
        // Every line of it, with the marks that make the hidden visible.
        let lines: Vec<String> =
            super::lines::display(std::slice::from_ref(command), usize::MAX / 2)
                .into_iter()
                .map(|l| l.text)
                .collect();
        rows.push((
            A11Y + 0x100 + i as u64,
            format!("Step {}: {}", i + 1, lines.join(" ")),
            false,
        ));
    }
    if form.must_read() && !form.readable() {
        rows.push((
            A11Y + 6,
            "Read to the end first. Show more of the commands".to_owned(),
            false,
        ));
    }
    if let Some((text, _)) = form.sentence() {
        rows.push((A11Y + 1, text, false));
    }
    if let Some((None, wrong)) = &form.wrong {
        rows.push((A11Y + 2, format!("Problem: {wrong}"), false));
    }
    if form.can_type {
        rows.push((A11Y + 3, TYPE_IT.into(), false));
    }
    rows.push((A11Y + 4, form.run_label(), false));
    panels::AccessiblePanel {
        id: A11Y + 5,
        label: "Workflow".into(),
        rows,
    }
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "text",
        Kind::List => "choose one",
        Kind::YesNo => "yes or no",
        Kind::File => "file",
        Kind::Folder => "folder",
        Kind::Server => "server",
        Kind::Cluster => "cluster",
        Kind::Pod => "pod",
        Kind::Secret => "secret",
    }
}

impl App {
    pub(in crate::app) fn workflows_form_accessible_click(&mut self, node: u64) -> bool {
        if self.workflows.form.is_none() {
            return false;
        }
        match node.checked_sub(A11Y) {
            Some(3) => self.workflows_form_run(true),
            Some(4) => self.workflows_form_run(false),
            Some(6) => self.workflows_form_scroll(12),
            Some(n) if (0x10..0x100).contains(&n) => {
                let at = (n - 0x10) as usize;
                if let Some(form) = &mut self.workflows.form
                    && at < form.fields.len()
                {
                    form.focus = at;
                }
            }
            _ => return false,
        }
        true
    }
}
