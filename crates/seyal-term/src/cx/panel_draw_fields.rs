//! The fields of the host panel, drawn: the boxes of the Details tab, what each one holds, the
//! reason one is refused and the lines of More options.

use super::*;

/// What a box holds.
struct Box_<'a> {
    stop: Stop,
    value: String,
    placeholder: &'a str,
    mono: bool,
    read_only: bool,
    invalid: bool,
    /// Words at the right, and their colour.
    note: Option<(String, UiColor)>,
    chevron: bool,
}

impl<'a> Box_<'a> {
    fn new(stop: Stop, value: String) -> Self {
        Self {
            stop,
            value,
            placeholder: "",
            mono: false,
            read_only: false,
            invalid: false,
            note: None,
            chevron: false,
        }
    }
}

pub(super) fn label(pen: &mut Pen<'_>, at: [f32; 2], width: f32, text: &str) {
    let second = pen.second();
    pen.text(
        [at[0], at[1], width, 17.0],
        text,
        12.0,
        second,
        Weight::Semibold,
    );
}

/// The ground of a box: its fill, and the outline of the keyboard or of a refusal.
fn ground(app: &App, pen: &mut Pen<'_>, stop: Stop, rect: UiRect, invalid: bool) {
    let colors = pen.colors;
    pen.hit(stop, rect);
    pen.fill(rect, 9.0, tokens::field(colors.dark));
    let here = view::focus(app) == Column::Panel && app.cx.panel.stop == stop;
    if invalid {
        pen.outline(rect, 9.0, colors.danger, 1.5);
        pen.ring(stop, rect);
    } else if here {
        pen.outline(rect, 9.0, colors.accent, 2.0);
    }
}

/// The text of a typed box, with the caret while it has the keyboard.
fn entry(app: &App, pen: &mut Pen<'_>, rect: UiRect, item: &Box_<'_>) {
    let [x, y, w, _] = rect;
    let here = view::focus(app) == Column::Panel
        && app.cx.panel.stop == item.stop
        && !item.read_only
        && app
            .cx
            .panel
            .menu
            .as_ref()
            .is_none_or(|_| menu::filters(app));
    let ink = if item.read_only {
        pen.second()
    } else {
        pen.colors.text
    };
    let face = crate::app::text_edit::Face {
        size: if item.mono { 12.5 } else { 13.0 },
        mono: item.mono,
    };
    let line = [x, y + 8.0, w.max(0.0), 18.0];
    if let Some(hit) = pen.hits.last_mut().filter(|hit| hit.stop == item.stop) {
        hit.text = Some((line, face));
    }
    if let Some(scene) = pen.scene.as_deref_mut() {
        let mut colors = pen.colors;
        colors.text = ink;
        crate::app::field_editor::Line {
            text: &item.value,
            edit: &app.cx.panel.edit,
            preedit: here.then_some(&app.preedit),
        }
        .draw_face(scene, line, face, item.placeholder, colors);
        if here && line[2] > 0.0 {
            scene.field_caret = scene.field_caret.and_then(|[x, y, w, h]| {
                let top = y.max(pen.body_clip[1]);
                let bottom = (y + h).min(pen.body_clip[1] + pen.body_clip[3]);
                (bottom > top).then_some([x, top, w, bottom - top])
            });
        }
    }
}

/// One box with one value.
fn boxed(app: &App, pen: &mut Pen<'_>, rect: UiRect, item: Box_<'_>) {
    let [x, y, w, h] = rect;
    ground(app, pen, item.stop, rect, item.invalid);
    let second = pen.second();
    let mut right = x + w - 11.0;
    if item.chevron {
        pen.icon([right - 6.0, y + h * 0.5], Icon::ChevronDown, second);
        right -= 20.0;
    }
    if let Some((note, color)) = &item.note {
        let width = (kit::text_width(note, 12.0) + 2.0).min(w * 0.6);
        right -= width;
        pen.cut(
            [right, y + 9.0, width, 17.0],
            note,
            12.0,
            *color,
            Weight::Regular,
        );
        right -= 8.0;
    }
    let room = (right - x - 11.0).max(0.0);
    if item.chevron {
        // A chosen value, not typed.
        if let Some(scene) = pen.scene.as_deref_mut() {
            let size = if item.mono { 12.5 } else { 13.0 };
            scene.text(UiText {
                rect: [x + 11.0, y + 8.0, room + 1.0, 18.0],
                text: kit::fit_end(&item.value, size, Weight::Regular, room),
                color: pen.colors.text,
                size,
                mono: item.mono,
                ..UiText::default()
            });
        }
    } else {
        entry(app, pen, [x + 11.0, y, room, h], &item);
    }
}

/// The rule under a refused field: a warning mark and the words, wrapped.
fn rule(pen: &mut Pen<'_>, x: f32, y: f32, w: f32, why: &str) -> f32 {
    let danger = pen.colors.danger;
    if let Some(scene) = pen.scene.as_deref_mut() {
        let mid = [x + 7.0, y + 8.0];
        let point = |dx: f32, dy: f32| [mid[0] + dx, mid[1] + dy];
        for (a, b) in [
            (point(0.0, -5.5), point(6.0, 5.0)),
            (point(6.0, 5.0), point(-6.0, 5.0)),
            (point(-6.0, 5.0), point(0.0, -5.5)),
            (point(0.0, -1.5), point(0.0, 1.5)),
            (point(0.0, 3.2), point(0.1, 3.2)),
        ] {
            scene.shape(UiShape::stroke(a, b, 1.4, danger));
        }
    }
    let mut at = y;
    for line in kit::wrap_lines(why, w - 20.0, 12.0, 4) {
        pen.text(
            [x + 20.0, at, w - 16.0, HELP],
            &line,
            12.0,
            danger,
            Weight::Regular,
        );
        at += HELP;
    }
    at - y
}

/// The words of the refusal of a field, if it has one.
pub(super) fn refused<'a>(app: &'a App, record: &Record, field: Field) -> Option<&'a str> {
    app.cx.panel.drafts.get(&record.id, field)?.error.as_deref()
}

/// What a field shows when the host follows the SSH config and is not edited here: the value
/// saved here, else the one the config gives.
pub(super) fn effective(app: &App, record: &Record, field: Field) -> String {
    let read = app.cx.panel.effective.get(&record.id);
    let found = read.and_then(Option::as_ref);
    let saved = record.saved(field);
    // A read that failed says so; an empty field would claim the file sets nothing.
    let failed = matches!(read, Some(None));
    let from = |get: fn(&fields::Effective) -> &str| {
        let missing = if failed { NOT_READ } else { "" };
        found.map_or(missing, get).to_owned()
    };
    match field {
        Field::Address => found
            .map(|e| e.host.clone())
            .filter(|h| !h.is_empty())
            .unwrap_or(saved),
        _ if !saved.is_empty() => saved,
        Field::User => from(|e| &e.user),
        Field::Port => from(|e| &e.port),
        _ => saved,
    }
}

fn typed_box<'a>(
    app: &App,
    record: &Record,
    field: Field,
    locked: bool,
    placeholder: &'a str,
) -> Box_<'a> {
    // Under `ssh_alias` the address is the config's: it is shown, not typed.
    let locked = locked || (field == Field::Address && record.ssh_alias.is_some());
    let value = if locked {
        effective(app, record, field)
    } else {
        text_of(app, record, field)
    };
    let mut item = Box_::new(Stop::Field(field), value);
    item.placeholder = placeholder;
    item.mono = matches!(field, Field::Address | Field::User | Field::Port);
    item.read_only = locked;
    item.invalid = refused(app, record, field).is_some();
    item
}

/// Chips, then the entry, wrapping; returns the box's height.
fn chip_box(
    app: &App,
    pen: &mut Pen<'_>,
    [x, y, w]: [f32; 3],
    chips: &[String],
    item: Box_<'_>,
    chevron: bool,
) -> f32 {
    let room = w - 22.0 - if chevron { 20.0 } else { 0.0 };
    let typed = kit::text_width(&item.value, 13.0) + 24.0;
    // Where each chip and the entry go.
    let (mut left, mut line) = (0.0, 0usize);
    let mut places = Vec::new();
    for chip in chips {
        let width = (kit::text_width(chip, 11.5) + 14.0).min(room);
        if left > 0.0 && left + width > room {
            (left, line) = (0.0, line + 1);
        }
        places.push((left, line, width));
        left += width + 4.0;
    }
    if left > 0.0 && left + typed.min(room).max(40.0) > room {
        (left, line) = (0.0, line + 1);
    }
    let height = BOX + line as f32 * 26.0;
    ground(app, pen, item.stop, [x, y, w, height], item.invalid);
    let colors = pen.colors;
    let second = pen.second();
    for (chip, (at, row, width)) in chips.iter().zip(&places) {
        let top = y + 6.0 + *row as f32 * 26.0;
        pen.fill(
            [x + 11.0 + at, top, *width, 22.0],
            6.0,
            tokens::field(colors.dark),
        );
        pen.cut(
            [x + 18.0 + at, top + 3.0, width - 12.0, 17.0],
            chip,
            11.5,
            second,
            Weight::Regular,
        );
    }
    let top = y + line as f32 * 26.0;
    let gap = if left > 0.0 { 4.0 } else { 0.0 };
    entry(
        app,
        pen,
        [x + 11.0 + left + gap, top, room - left - gap, BOX],
        &item,
    );
    if chevron {
        pen.icon([x + w - 17.0, y + 17.0], Icon::ChevronDown, second);
    }
    height
}

/// The host a hop names, else the hop itself.
pub(super) fn hop_name(app: &App, hop: &str) -> String {
    view::hosts(app)
        .iter()
        .find(|h| menu::hop_of(app, h) == hop)
        .map_or_else(|| hop.to_owned(), |h| h.label.clone())
}

pub(super) fn environment_words(app: &App, host: &Host, record: &Record) -> (String, bool) {
    let shown = |name: &str| {
        view::labels(app)
            .iter()
            .find(|l| l.name == name)
            .map_or_else(|| name.to_owned(), |l| l.display.clone())
    };
    match &record.environment {
        Some(own) => (shown(own), false),
        None => match &host.env {
            Some(env) => (env.display.clone(), true),
            None => ("None".to_owned(), false),
        },
    }
}

pub(super) fn key_words(app: &App, record: &Record) -> (String, Option<&'static str>) {
    let read = app.cx.panel.effective.get(&record.id);
    let found = read.and_then(Option::as_ref);
    let path = record
        .identity_file
        .as_deref()
        .or_else(|| found.and_then(|e| e.key.as_deref()));
    // A host of the SSH config whose key was not read is not said to use the default.
    let unread = match read {
        Some(None) => Some(NOT_READ),
        Some(Some(e)) if !e.key_read => Some(CONFIG_KEY),
        _ => None,
    };
    match path {
        Some(path) => (
            fields::leaf(path).to_owned(),
            app.cx
                .panel
                .keys
                .iter()
                .find(|k| k.path == path)
                .map(|k| k.state),
        ),
        None => (unread.unwrap_or(DEFAULT_KEY).to_owned(), None),
    }
}

/// What an empty port means: 22, or for a host that follows the SSH config what the config
/// gives, when that was read.
pub(super) fn unset_port(app: &App, record: &Record) -> String {
    if record.ssh_alias.is_none() {
        return "22".to_owned();
    }
    let found = app.cx.panel.effective.get(&record.id);
    let found = found.and_then(Option::as_ref);
    let port = found.map(|e| e.port.clone()).filter(|p| !p.is_empty());
    port.unwrap_or_else(|| FROM_CONFIG.to_owned())
}

/// The Details tab's fields from `y` down; returns their height.
pub(super) fn details(
    app: &App,
    pen: &mut Pen<'_>,
    [x, y, w]: [f32; 3],
    host: &Host,
    record: &Record,
) -> f32 {
    let second = pen.second();
    let locked = read_only(app, record);
    let mut at = y;
    if record.ssh_alias.is_some() {
        at += config_card(app, pen, [x, at, w], record) + GAP;
    }
    // Address, user and port on one line.
    let port = unset_port(app, record);
    // Wider where it says in words that the port is not known here, so they are read whole.
    let port_w = if port == FROM_CONFIG && record.port.is_none() {
        kit::text_width(FROM_CONFIG, 13.0) + 24.0
    } else {
        PORT_W
    };
    let address = w - USER_W - port_w - 16.0;
    let columns = [
        (Field::Address, x, address, ""),
        // Its box is narrow: the words above the fields say the rest.
        (Field::User, x + address + 8.0, USER_W, "SSH config"),
        (Field::Port, x + w - port_w, port_w, port.as_str()),
    ];
    for (field, left, width, placeholder) in columns {
        label(pen, [left, at], width, field.label());
        let item = typed_box(app, record, field, locked, placeholder);
        boxed(app, pen, [left, at + CAP, width, BOX], item);
    }
    at += CAP + BOX;
    for field in [Field::Address, Field::User, Field::Port] {
        if let Some(why) = refused(app, record, field) {
            let why = why.to_owned();
            at += 6.0;
            at += rule(pen, x, at, w, &why);
        }
    }
    at += GAP;
    // Connect through.
    label(pen, [x, at], w, Field::Through.label());
    at += CAP;
    let hops: Vec<String> = match (&record.proxy_jump, locked) {
        (None, true) => app
            .cx
            .panel
            .effective
            .get(&record.id)
            .and_then(Option::as_ref)
            .and_then(|e| e.through.clone())
            .into_iter()
            .collect(),
        _ => record.hops().iter().map(|h| hop_name(app, h)).collect(),
    };
    let mut through = typed_box(app, record, Field::Through, false, "");
    through.read_only = locked;
    at += chip_box(app, pen, [x, at, w], &hops, through, !locked) + 6.0;
    for line in kit::wrap_lines(CHAIN_HELP, w, 12.0, 3) {
        pen.text([x, at, w + 4.0, HELP], &line, 12.0, second, Weight::Regular);
        at += HELP;
    }
    if let Some(why) = refused(app, record, Field::Through) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    at += GAP;
    // Key.
    label(pen, [x, at], w, Field::Key.label());
    at += CAP;
    let (name, loaded) = key_words(app, record);
    let mut key = Box_::new(Stop::Field(Field::Key), name);
    key.mono = record.identity_file.is_some() || loaded.is_some();
    key.chevron = true;
    key.invalid = refused(app, record, Field::Key).is_some();
    key.note = loaded.map(|state| {
        let ink = if state == "Loaded" {
            pen.colors.status_color(Status::Succeeded)
        } else {
            second
        };
        (state.to_owned(), ink)
    });
    boxed(app, pen, [x, at, w, BOX], key);
    at += BOX + 6.0;
    for line in kit::wrap_lines(KEY_HELP, w, 12.0, 3) {
        pen.text([x, at, w + 4.0, HELP], &line, 12.0, second, Weight::Regular);
        at += HELP;
    }
    if let Some(why) = refused(app, record, Field::Key) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    if app.cx.panel.applies.contains(&record.id) && !host.panes.is_empty() {
        at += 6.0;
        pen.text([x, at, w, HELP], APPLIES, 12.0, second, Weight::Regular);
        at += HELP;
    }
    at += GAP;
    let line = pen.line();
    pen.fill([x, at, w, 1.0], 0.0, line);
    at += 1.0 + GAP;
    // Group and environment.
    let half = (w - 8.0) * 0.5;
    label(pen, [x, at], half, Field::Group.label());
    label(pen, [x + half + 8.0, at], half, Field::Environment.label());
    at += CAP;
    let mut group = Box_::new(
        Stop::Field(Field::Group),
        host.group.clone().unwrap_or_else(|| "None".to_owned()),
    );
    group.chevron = true;
    boxed(app, pen, [x, at, half, BOX], group);
    let (words, inherited) = environment_words(app, host, record);
    let mut environment = Box_::new(Stop::Field(Field::Environment), words);
    environment.chevron = true;
    environment.note = inherited.then(|| (FROM_GROUP.to_owned(), second));
    boxed(app, pen, [x + half + 8.0, at, half, BOX], environment);
    at += BOX;
    at += 6.0;
    for line in kit::wrap_lines(LABEL_HELP, w, 12.0, 3) {
        pen.text([x, at, w + 4.0, HELP], &line, 12.0, second, Weight::Regular);
        at += HELP;
    }
    for field in [Field::Group, Field::Environment] {
        if let Some(why) = refused(app, record, field) {
            let why = why.to_owned();
            at += 6.0;
            at += rule(pen, x, at, w, &why);
        }
    }
    at += GAP;
    // Tags.
    label(pen, [x, at], w, Field::Tags.label());
    at += CAP;
    let mut tags = typed_box(app, record, Field::Tags, false, "");
    tags.read_only = locked;
    at += chip_box(app, pen, [x, at, w], &record.tags, tags, false);
    if let Some(why) = refused(app, record, Field::Tags) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    at += GAP;
    at += more(app, pen, [x, at, w], record, locked);
    at - y
}

fn more(app: &App, pen: &mut Pen<'_>, [x, y, w]: [f32; 3], record: &Record, locked: bool) -> f32 {
    let second = pen.second();
    let colors = pen.colors;
    let row = [x, y, w, 28.0];
    pen.hit(Stop::MoreOptions, row);
    let chevron = if app.cx.panel.more {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    pen.icon([x + 7.0, y + 14.0], chevron, second);
    let width = kit::text_width_w(MORE, 13.0, Weight::Medium);
    pen.text(
        [x + 20.0, y + 5.0, width + 4.0, 18.0],
        MORE,
        13.0,
        colors.text,
        Weight::Medium,
    );
    pen.cut(
        [x + 28.0 + width, y + 6.0, (w - 28.0 - width).max(0.0), 17.0],
        MORE_WORDS,
        12.0,
        second,
        Weight::Regular,
    );
    pen.ring(Stop::MoreOptions, row);
    let mut at = y + 28.0;
    if !app.cx.panel.more {
        return at - y;
    }
    at += GAP;
    label(pen, [x, at], w, Field::UploadDir.label());
    at += CAP;
    let upload = typed_box(app, record, Field::UploadDir, locked, "~");
    boxed(app, pen, [x, at, w, BOX], upload);
    at += BOX;
    if let Some(why) = refused(app, record, Field::UploadDir) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    at += GAP;
    let mut switches = vec![(Field::ForwardAgent, record.forward_agent)];
    if record.identity_file.is_some() {
        switches.push((Field::IdentitiesOnly, record.identities_only));
    }
    for (field, on) in switches {
        let stop = Stop::Field(field);
        let row = [x, at, w, 28.0];
        pen.hit(stop, row);
        pen.cut(
            [x, at + 5.0, w - 46.0, 18.0],
            field.label(),
            13.0,
            colors.text,
            Weight::Regular,
        );
        if let Some(scene) = pen.scene.as_deref_mut() {
            let knob = [x + w - 34.0, at + 4.0, 34.0, 20.0];
            for shape in kit::switch_shapes(knob, if on { 1.0 } else { 0.0 }, colors) {
                scene.shape(shape);
            }
        }
        pen.ring(stop, row);
        at += 28.0;
        if let Some(why) = refused(app, record, field) {
            let why = why.to_owned();
            at += 4.0;
            at += rule(pen, x, at, w, &why);
        }
        at += 6.0;
    }
    at - y
}
