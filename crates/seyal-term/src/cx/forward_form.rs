//! The New Forward form (and Edit) as a sentence: which way the port goes, then the ports and the
//! machine in words. It is an ordinary [`Form`] (same keys, Tab order, Return and Esc, the same
//! accessibility nodes); only the fields it has and how they are laid out are its own. `expose`
//! is never offered; a rule saved with it elsewhere keeps it, and its edit says so.

use serde_json::{Map, Value, json};

use super::{App, Overlay, UiRect, UiScene};
use crate::app::connections_forwards::Row;
use crate::app::form::{Choice, Control, Field, Form, Kind};
use crate::app::gpu::{UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState};
use crate::app::popover::form_ui::{self, FieldBox, Layout};
use crate::app::tokens;

pub(in crate::app) const PORT_ERROR: &str = "Port must be 1 to 65535.";
pub(in crate::app) const PORT_NOTE: &str = "Ports below 1024 usually need administrator rights.";
pub(in crate::app) const TOGETHER: &str = "Turn on together with this host\u{2019}s other forwards";
const SAVE: &str = "Save";
const SAVE_ON: &str = "Save and Turn On";

/// What the form knows beyond its fields.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Sheet {
    /// The host's name, as the sentence says it.
    pub host: String,
    /// The rule's kind when an existing rule is edited: a different kind is a new rule.
    pub editing: Option<String>,
    /// The edited rule listens on all interfaces; Save keeps that.
    exposed: bool,
    /// The other machine a reverse rule reaches; Save keeps it.
    beyond: Option<String>,
    /// In a window too low for the form: where the wheel left it, and the stop that had the
    /// keyboard then.
    wheel: Option<(usize, f32)>,
    /// Core's refusal that no field is the place for; it stands over the buttons.
    refusal: Option<String>,
    /// Save was pressed, not Save and Turn On.
    pub plain: bool,
    /// Fields the chosen kind does not show, kept so that going back to it finds them.
    stash: Vec<Field>,
    /// What an edit's fields held when it opened: only what differs is sent.
    was: Option<Map<String, Value>>,
}

/// What this machine is called in the sentence.
pub(in crate::app) fn this_machine() -> &'static str {
    if cfg!(target_os = "macos") {
        "This Mac"
    } else {
        "This computer"
    }
}

/// The same in the middle of a sentence.
pub(in crate::app) fn this_machine_inside() -> &'static str {
    if cfg!(target_os = "macos") {
        "this Mac"
    } else {
        "this computer"
    }
}

fn port(key: &str, label: String, placeholder: &str, value: Option<u64>) -> Field {
    let mut field = Field::new(
        key,
        &label,
        Control::Number {
            min: Some(1.0),
            max: Some(65535.0),
            integer: true,
        },
    );
    field.text = value.map(|v| v.to_string()).unwrap_or_default();
    field.placeholder = Some(placeholder.to_owned());
    field
}

fn words(key: &str, label: &str, value: &str, placeholder: &str) -> Field {
    let mut field = Field::new(key, label, Control::Text);
    field.text = value.to_owned();
    field.optional = true;
    field.placeholder = Some(placeholder.to_owned()).filter(|p| !p.is_empty());
    field
}

fn kind_field() -> Field {
    let choice = |value: &str, label: &str, tag: &str| {
        let mut choice = Choice::new(value, label);
        choice.badge = Some(tag.to_owned());
        choice
    };
    let inside = this_machine_inside();
    Field::new(
        "kind",
        "Kind",
        Control::Choice(vec![
            choice(
                "local",
                &format!("Use a port on the host from {inside}"),
                "local",
            ),
            choice(
                "reverse",
                &format!("Let the host use a port on {inside}"),
                "remote",
            ),
            choice("dynamic", "Browse the web through the host", "SOCKS proxy"),
        ]),
    )
}

/// The fields of one kind, in the order Tab goes through them.
fn keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "dynamic" => &["listen_port", "label", "auto_start"],
        "reverse" => &["listen_port", "target_port", "label", "auto_start"],
        _ => &[
            "listen_port",
            "target_port",
            "target_host",
            "label",
            "auto_start",
        ],
    }
}

fn blank_fields(host: &str) -> Vec<Field> {
    let mut auto = Field::new("auto_start", TOGETHER, Control::Toggle);
    auto.optional = false;
    vec![
        port("listen_port", String::new(), "8080", None),
        port("target_port", String::new(), "80", None),
        words("target_host", "Machine to reach", "", host),
        words("label", "Name", "", "optional"),
        auto,
    ]
}

/// The kind the form is for now.
pub(in crate::app) fn kind_of(form: &Form) -> String {
    if let Kind::Forward(sheet) = &form.kind
        && let Some(kind) = &sheet.editing
    {
        return kind.clone();
    }
    form.fields
        .iter()
        .find(|f| f.key == "kind")
        .and_then(Field::picked)
        .map_or_else(|| "local".to_owned(), |c| c.value.clone())
}

/// Puts the fields of the chosen kind in the form, keeping what was typed, with the words the
/// sentence gives them.
fn arrange(form: &mut Form) {
    let kind = kind_of(form);
    let Kind::Forward(sheet) = &mut form.kind else {
        return;
    };
    let host = sheet.host.clone();
    let beyond = sheet.beyond.clone();
    let mut pool: Vec<Field> = std::mem::take(&mut sheet.stash);
    let mut chosen = None;
    for field in form.fields.drain(..) {
        if field.key == "kind" {
            chosen = Some(field);
        } else {
            pool.push(field);
        }
    }
    let mut fields: Vec<Field> = chosen.into_iter().collect();
    for key in keys(&kind) {
        if let Some(at) = pool.iter().position(|f| f.key == *key) {
            fields.push(pool.remove(at));
        }
    }
    sheet.stash = pool;
    let inside = this_machine_inside();
    for field in &mut fields {
        match field.key.as_str() {
            "listen_port" => {
                field.label = if kind == "reverse" {
                    format!("Port on {host}")
                } else {
                    format!("Port on {inside}")
                };
                field.placeholder = Some(match kind.as_str() {
                    "reverse" => "9000".to_owned(),
                    "dynamic" => "1080".to_owned(),
                    _ => "8080".to_owned(),
                });
            }
            "target_port" => {
                field.label = if kind == "reverse" {
                    format!("Port on {}", beyond.as_deref().unwrap_or(inside))
                } else {
                    "Port to reach".to_owned()
                };
                field.placeholder = Some(if kind == "reverse" { "3000" } else { "80" }.to_owned());
            }
            "target_host" => field.placeholder = Some(host.clone()).filter(|h| !h.is_empty()),
            _ => {}
        }
    }
    form.fields = fields;
    note_low_port(form);
}

fn note_low_port(form: &mut Form) {
    if let Some(field) = form.fields.iter_mut().find(|f| f.key == "listen_port") {
        let low = field
            .text
            .trim()
            .parse::<u32>()
            .is_ok_and(|p| (1..1024).contains(&p));
        field.help = low.then(|| PORT_NOTE.to_owned());
    }
}

fn sheet(host: &str, editing: Option<String>) -> Box<Sheet> {
    Box::new(Sheet {
        host: host.to_owned(),
        editing,
        exposed: false,
        beyond: None,
        refusal: None,
        wheel: None,
        plain: false,
        stash: Vec::new(),
        was: None,
    })
}

/// New Forward on the host `host_id`, named `host` in the sentence.
pub(in crate::app) fn new_form(host_id: &str, host: &str) -> Form {
    let mut fields = vec![kind_field()];
    fields.extend(blank_fields(host));
    let mut form = Form::new("forward.rule_add", &title(host), SAVE_ON, fields);
    form.also = Some(SAVE.to_owned());
    form.kind = Kind::Forward(sheet(host, None));
    form.preset.insert("host_id".to_owned(), json!(host_id));
    arrange(&mut form);
    form
}

fn title(host: &str) -> String {
    if host.is_empty() {
        "New Forward".to_owned()
    } else {
        format!("New Forward on {host}")
    }
}

/// Edit of a saved rule, filled with what it holds: the same sentence, and the kind stays.
pub(in crate::app) fn edit(host_id: &str, host: &str, row: &Row) -> Option<Form> {
    let rule_id = row.rule_id.as_deref()?;
    if !editable(row) {
        return None;
    }
    let rule = &row.rule;
    let mut fields = blank_fields(host);
    for field in &mut fields {
        match field.key.as_str() {
            "listen_port" => field.text = number(&rule["listen_port"]),
            "target_port" => field.text = number(&rule["target_port"]),
            "target_host" => {
                let target = rule["target_host"].as_str().unwrap_or("");
                if !matches!(target, "127.0.0.1" | "localhost") {
                    field.text = crate::app::panels::name(target);
                }
            }
            "label" => field.text = crate::app::panels::name(rule["label"].as_str().unwrap_or("")),
            "auto_start" => field.on = row.auto_start,
            _ => {}
        }
    }
    let mut form = Form::new(
        "forward.rule_edit",
        &format!("Edit {}", row.title),
        SAVE,
        fields,
    );
    form.kind = Kind::Forward(sheet(host, row.rule["kind"].as_str().map(str::to_owned)));
    form.preset.insert("host_id".to_owned(), json!(host_id));
    form.preset.insert("rule_id".to_owned(), json!(rule_id));
    if let Kind::Forward(sheet) = &mut form.kind {
        sheet.exposed = rule["expose"] == true;
        let target = rule["target_host"].as_str().unwrap_or("");
        let here = matches!(target, "" | "127.0.0.1" | "localhost" | "::1");
        if rule["kind"] == "reverse" && !here {
            sheet.beyond = Some(crate::app::panels::name(target));
        }
    }
    arrange(&mut form);
    let was = values_of(&form);
    if let Kind::Forward(sheet) = &mut form.kind {
        sheet.was = Some(was);
    }
    Some(form)
}

/// Whether the rule's values can be written back as they are.
pub(in crate::app) fn editable(row: &Row) -> bool {
    crate::app::panels::intact(&row.rule, &["target_host", "label"])
}

fn number(value: &Value) -> String {
    value.as_u64().map(|v| v.to_string()).unwrap_or_default()
}

/// Gives a form made before the host's name was known its sentence.
pub(in crate::app) fn named(mut form: Form, host: &str) -> Form {
    let host = crate::app::panels::name(host);
    if let Kind::Forward(sheet) = &mut form.kind {
        sheet.host = host.clone();
        if sheet.editing.is_none() {
            form.title = title(&host);
        }
    }
    arrange(&mut form);
    form
}

/// A field changed: another kind has other fields, and a low port gets its note.
pub(in crate::app) fn changed(form: &mut Form, at: usize) {
    if let Kind::Forward(sheet) = &mut form.kind {
        sheet.refusal = None;
    }
    if form.fields.get(at).is_some_and(|f| f.key == "kind") {
        arrange(form);
    } else {
        note_low_port(form);
    }
}

/// The port rule in this form's words.
pub(in crate::app) fn reword(form: &mut Form) {
    for field in &mut form.fields {
        if matches!(field.control, Control::Number { .. }) && field.error.is_some() {
            field.error = Some(PORT_ERROR.to_owned());
        }
    }
}

/// The form's values, a name and a machine always as the text typed.
fn values_of(form: &Form) -> Map<String, Value> {
    let mut values = form.values();
    for field in &form.fields {
        if matches!(field.key.as_str(), "label" | "target_host") && values.contains_key(&field.key)
        {
            values.insert(
                field.key.clone(),
                json!(crate::app::form::trim_spaces(&field.text)),
            );
        }
    }
    values
}

/// What the form sends: its values for a new rule; for an edit, only what changed.
pub(in crate::app) fn params(form: &Form) -> Value {
    let mut values = values_of(form);
    if let Kind::Forward(sheet) = &form.kind
        && let Some(was) = &sheet.was
    {
        // Core keeps what is not sent: an emptied name is cleared, and an emptied machine
        // means the host itself again.
        for (key, emptied) in [("label", Value::Null), ("target_host", json!("127.0.0.1"))] {
            if was.contains_key(key) && !values.contains_key(key) {
                values.insert(key.to_owned(), emptied);
            }
        }
        values.retain(|key, value| form.preset.contains_key(key) || was.get(key) != Some(value));
    }
    Value::Object(values)
}

impl App {
    /// Saves a submitted forward form, and turns the new rule on when that was the button.
    pub(in crate::app) fn forward_form_run(&mut self, form: Form) {
        let Kind::Forward(sheet) = &form.kind else {
            return;
        };
        let open = !sheet.plain && sheet.editing.is_none();
        let params = params(&form);
        let host_id = params["host_id"].as_str().unwrap_or("").to_owned();
        match self.rt.call(&form.action, params) {
            Ok(rule) => {
                self.form = None;
                self.set_overlay(Overlay::None);
                super::pages::changed(self);
                self.refresh_hosts();
                if open && let Some(rule_id) = rule["rule_id"].as_str() {
                    let rule_id = rule_id.to_owned();
                    super::pages::turn_on(self, &host_id, &rule_id);
                }
            }
            // The form stays, with what was typed and Core's words.
            Err(error) => {
                let why = crate::app::panels::plain(&error.message, 200);
                if let Some(shown) = self.form.as_mut() {
                    let at = field_of(&why)
                        .and_then(|key| shown.fields.iter().position(|f| f.key == key));
                    for field in &mut shown.fields {
                        field.error = None;
                    }
                    if let Kind::Forward(sheet) = &mut shown.kind {
                        sheet.refusal = at.is_none().then(|| why.clone());
                    }
                    if let Some(at) = at {
                        shown.fields[at].error = Some(why.clone());
                        shown.focus = at;
                    }
                }
                self.announce(why);
            }
        }
        self.force_dirty = true;
    }
}

// ---------------------------------------------------------------- layout and drawing

const WIDTH: f32 = 500.0;
const MARGIN: f32 = 16.0;
/// The room kept above and under the form in a low window.
const LOW_MARGIN: f32 = 8.0;
const PAD: f32 = 18.0;
const HEAD: f32 = 52.0;
const RADIO: f32 = 40.0;
const INPUT: f32 = 34.0;
const LINE: f32 = 44.0;
const PORT_W: f32 = 78.0;
const FOOT: f32 = 58.0;

/// A line of the sentence: fixed words, and the field that goes between them.
type Parts = Vec<(String, Option<&'static str>)>;

/// The fixed words around the inline fields, with where each goes, in `width`.
fn sentence(kind: &str, host: &str, beyond: Option<&str>, width: f32) -> Vec<Parts> {
    let inside = this_machine_inside();
    let word = |w: &str| (w.to_owned(), None);
    let field = |key: &'static str| (String::new(), Some(key));
    match kind {
        "reverse" => vec![
            vec![
                word("Port"),
                field("listen_port"),
                (format!("on {host} reaches"), None),
            ],
            vec![
                word("port"),
                field("target_port"),
                (
                    beyond.map_or_else(
                        || format!("on {inside}"),
                        |to| {
                            let to = kit::fit_end(to, 13.0, kit::Weight::Regular, 260.0);
                            format!("on {to}")
                        },
                    ),
                    None,
                ),
            ],
        ],
        "dynamic" => {
            let whole = format!("on {inside} is a SOCKS proxy through {host}");
            let mut line = vec![word("Port"), field("listen_port")];
            let taken = kit::text_width("Port", 13.0) + 10.0 + PORT_W + 10.0;
            if taken + kit::text_width(&whole, 13.0) + 4.0 <= width {
                line.push((whole, None));
                vec![line]
            } else {
                line.push((format!("on {inside} is a SOCKS proxy"), None));
                vec![line, vec![(format!("through {host}"), None)]]
            }
        }
        _ => vec![
            vec![
                word("Port"),
                field("listen_port"),
                (format!("on {inside} reaches"), None),
            ],
            vec![
                word("port"),
                field("target_port"),
                word("on"),
                field("target_host"),
            ],
        ],
    }
}

/// The line under the sentence.
pub(in crate::app) fn help(kind: &str, host: &str) -> String {
    let this = if cfg!(target_os = "macos") {
        "Only this Mac can use the port."
    } else {
        "Only this computer can use the port."
    };
    match kind {
        "reverse" => format!("Only {host} can use the port."),
        "dynamic" => this.to_owned(),
        _ => format!("Leave the machine empty for {host} itself. {this}"),
    }
}

/// The line under the sentence of a rule that is saved for all interfaces.
fn exposed_help(kind: &str, host: &str) -> String {
    match kind {
        "reverse" => {
            format!("Saved for all interfaces: other machines that reach {host} may use the port.")
        }
        "dynamic" => "Saved for all interfaces: other machines that reach this one can use the \
                      port."
            .to_owned(),
        _ => format!(
            "Leave the machine empty for {host} itself. Saved for all interfaces: other \
             machines that reach this one can use the port."
        ),
    }
}

/// Core's refusal shown over the buttons.
pub(in crate::app) fn refusal(form: &Form) -> Option<String> {
    match &form.kind {
        Kind::Forward(sheet) => sheet.refusal.clone(),
        _ => None,
    }
}

/// The field Core's words are about.
fn field_of(why: &str) -> Option<&'static str> {
    ["target_port", "target_host", "label"]
        .into_iter()
        .find(|key| why.contains(key))
        .or_else(|| {
            let port = why.contains("listens on") || why.contains("ports must");
            port.then_some("listen_port")
        })
}

/// The line under a forward's sentence, as drawn: `None` for another kind of form.
pub(in crate::app) fn line_under(form: &Form) -> Option<String> {
    let Kind::Forward(sheet) = &form.kind else {
        return None;
    };
    let kind = kind_of(form);
    Some(if sheet.exposed {
        exposed_help(&kind, &sheet.host)
    } else {
        help(&kind, &sheet.host)
    })
}

/// The notes under the help: a refused port, else the low-port note.
fn notes(form: &Form) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for field in &form.fields {
        if let Some(error) = &field.error {
            out.push((error.clone(), true));
        }
    }
    out.extend(refusal(form).map(|why| (why, true)));
    out.dedup();
    if out.is_empty() {
        out.extend(
            form.fields
                .iter()
                .filter_map(|f| f.help.clone())
                .map(|h| (h, false)),
        );
    }
    out
}

struct Plan {
    layout: Layout,
    words: Vec<(UiRect, String)>,
    help: Vec<(UiRect, String, bool)>,
    name_label: UiRect,
    /// How far the body is scrolled, and how far it can be.
    up: f32,
    most: f32,
}

fn plan(form: &Form, width: f32, height: f32) -> Plan {
    let Kind::Forward(sheet) = &form.kind else {
        unreachable!("a forward form");
    };
    let kind = kind_of(form);
    let w = (width - 2.0 * MARGIN).clamp(0.0, WIDTH);
    let x = (width - w) * 0.5 + PAD;
    let inner = w - 2.0 * PAD;
    let help_text = line_under(form).unwrap_or_default();
    let mut help_lines: Vec<(String, bool)> = kit::wrap_lines(&help_text, inner, 12.0, 3)
        .into_iter()
        .map(|line| (line, false))
        .collect();
    help_lines.extend(notes(form));
    let radios = if sheet.editing.is_none() {
        3.0 * RADIO + 2.0 * 6.0 + 14.0
    } else {
        0.0
    };
    let lines = sentence(&kind, &sheet.host, sheet.beyond.as_deref(), inner);
    let tall = HEAD
        + radios
        + lines.len() as f32 * LINE
        + help_lines.len() as f32 * 18.0
        + 10.0
        + LINE
        + 34.0
        + FOOT;
    // A window too low for it: the title and the buttons stay, and what is between scrolls.
    let shown = tall.min(height - 2.0 * LOW_MARGIN).max(HEAD + FOOT);
    let top = ((height - shown) * 0.5).max(LOW_MARGIN.min(height * 0.5));
    let panel = [(width - w) * 0.5, top, w, shown];
    let mut y = top + HEAD;
    let mut boxes: Vec<FieldBox> = Vec::new();
    let mut put = |key: &str, control: UiRect, options: Vec<UiRect>| {
        if let Some(index) = form.fields.iter().position(|f| f.key == key) {
            boxes.push(FieldBox {
                index,
                label: [control[0], control[1], 0.0, 0.0],
                control,
                options,
                first_option: 0,
                aux: None,
                aux2: None,
                note: [0.0; 4],
            });
        }
    };
    if sheet.editing.is_none() {
        let options: Vec<UiRect> = (0..3)
            .map(|i| [x, y + i as f32 * (RADIO + 6.0), inner, RADIO])
            .collect();
        put("kind", [x, y, inner, radios - 14.0], options);
        y += radios;
    }
    let mut words = Vec::new();
    for line in lines {
        let mut at = x;
        for (word, field) in line {
            match field {
                Some(key) => {
                    let wide = if key == "target_host" {
                        (x + inner - at).max(PORT_W)
                    } else {
                        PORT_W
                    };
                    put(key, [at, y, wide, INPUT], Vec::new());
                    at += wide + 10.0;
                }
                None => {
                    let wide = kit::text_width(&word, 13.0) + 4.0;
                    words.push(([at, y, wide.min(x + inner - at), INPUT], word));
                    at += wide + 6.0;
                }
            }
        }
        y += LINE;
    }
    y -= 4.0;
    let mut help: Vec<(UiRect, String, bool)> = help_lines
        .into_iter()
        .map(|(line, bad)| {
            let rect = [x, y, inner, 18.0];
            y += 18.0;
            (rect, line, bad)
        })
        .collect();
    y += 12.0;
    let mut name_label = [x, y, 50.0, INPUT];
    put("label", [x + 56.0, y, inner - 56.0, INPUT], Vec::new());
    y += LINE;
    put("auto_start", [x, y, inner, 24.0], Vec::new());
    let (mut scrolled, mut furthest) = (0.0, 0.0);
    if shown < tall {
        let body = [top + HEAD - 4.0, top + shown - FOOT];
        let most = tall - shown;
        let up = match sheet.wheel.filter(|(focus, _)| *focus == form.focus) {
            Some((_, up)) => up,
            None => follow(form, &boxes, body[1]),
        }
        .clamp(0.0, most);
        (scrolled, furthest) = (up, most);
        let moved = |r: &mut UiRect| {
            r[1] -= up;
            let seen = r[1] >= body[0] && r[1] + r[3] <= body[1];
            if !seen {
                (r[2], r[3]) = (0.0, 0.0);
            }
            seen
        };
        for boxed in &mut boxes {
            moved(&mut boxed.control);
            for option in &mut boxed.options {
                moved(option);
            }
        }
        boxes.retain(|b| b.control[3] > 0.0 || b.options.iter().any(|r| r[3] > 0.0));
        words.retain_mut(|(r, _)| moved(r));
        help.retain_mut(|(r, ..)| moved(r));
        moved(&mut name_label);
    }
    let foot = top + shown - FOOT + 14.0;
    let right = panel[0] + w - PAD;
    let primary = kit::button_width(&form.submit, None, false);
    let run = [right - primary, foot, primary, kit::BUTTON_HEIGHT];
    let mut next = run[0] - 8.0;
    let also = form.also.as_ref().map(|label| {
        let wide = kit::button_width(label, None, false);
        next -= wide;
        let rect = [next, foot, wide, kit::BUTTON_HEIGHT];
        next -= 8.0;
        rect
    });
    let wide = kit::button_width(&form.cancel, None, false);
    let cancel = [next - wide, foot, wide, kit::BUTTON_HEIGHT];
    Plan {
        layout: Layout {
            panel,
            back: [0.0; 4],
            fields: boxes,
            cancel,
            run,
            also,
        },
        words,
        help,
        name_label,
        up: scrolled,
        most: furthest,
    }
}

/// How far the body is scrolled for the field with the keyboard to show above `end`; the
/// buttons show it all.
fn follow(form: &Form, boxes: &[FieldBox], end: f32) -> f32 {
    let Some(at) = boxes.iter().find(|b| b.index == form.focus) else {
        return f32::MAX;
    };
    let chosen = form.fields[at.index].index;
    let rect = at.options.get(chosen).copied().unwrap_or(at.control);
    (rect[1] + rect[3] + 8.0 - end).max(0.0)
}

/// The wheel over the form: whether it is taller than the window and takes it.
pub(in crate::app) fn wheel(form: &mut Form, width: f32, height: f32, by: f32) -> bool {
    if !matches!(form.kind, Kind::Forward(_)) {
        return false;
    }
    let before = plan(form, width, height);
    let focus = form.focus;
    let Kind::Forward(sheet) = &mut form.kind else {
        return false;
    };
    let now = sheet.wheel.filter(|(at, _)| *at == focus).map(|(_, up)| up);
    // Following the keyboard: the first turn starts from what shows.
    let now = now.unwrap_or(before.up);
    sheet.wheel = Some((focus, (now + by).clamp(0.0, before.most)));
    before.most > 0.0
}

/// Where the form's controls are: what `form_ui` hits.
pub(in crate::app) fn layout(form: &Form, width: f32, height: f32) -> Layout {
    plan(form, width, height).layout
}

fn put(scene: &mut UiScene, rect: UiRect, text: &str, size: f32, color: [u8; 4], bold: bool) {
    if rect[2] > 0.0 && !text.is_empty() {
        scene.text(UiText {
            rect,
            text: text.to_owned(),
            color,
            size,
            medium: bold,
            ..UiText::default()
        });
    }
}

pub(in crate::app) fn draw(app: &App, scene: &mut UiScene, form: &Form, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let plan = plan(form, width, height);
    let second = tokens::text_secondary(colors.dark);
    kit::popover_surface(scene, plan.layout.panel, kit::Radius::Dialog, colors);
    let [px, py, pw, ph] = plan.layout.panel;
    scene.text(UiText {
        rect: [px + PAD, py + 16.0, pw - 2.0 * PAD, 22.0],
        text: form.title.clone(),
        color: colors.text,
        size: 16.0,
        weight: true,
        ..UiText::default()
    });
    for (rect, word) in &plan.words {
        put(scene, *rect, word, 13.0, colors.text, false);
    }
    for (rect, line, bad) in &plan.help {
        put(
            scene,
            *rect,
            line,
            12.0,
            if *bad { colors.danger } else { second },
            false,
        );
    }
    put(scene, plan.name_label, "Name", 13.0, colors.text, false);
    for boxed in &plan.layout.fields {
        let field = &form.fields[boxed.index];
        let focused = form.focus == boxed.index;
        match &field.control {
            Control::Choice(options) => {
                for (i, (rect, option)) in boxed.options.iter().zip(options).enumerate() {
                    let on = i == field.index;
                    if on {
                        scene.shape(tokens::raised_shape(*rect, 10.0, colors.dark));
                        if focused {
                            kit::focus_ring(scene, *rect, colors);
                        }
                    }
                    let mid = rect[1] + rect[3] * 0.5;
                    let dot = [rect[0] + 10.0, mid - 8.0, 16.0, 16.0];
                    scene.shape(UiShape {
                        rect: dot,
                        fill: if on { colors.accent } else { [0; 4] },
                        border: if on { colors.accent } else { second },
                        border_width: Some(1.5),
                        radii: [8.0; 4],
                        ..UiShape::default()
                    });
                    if on {
                        scene.shape(UiShape {
                            rect: [dot[0] + 5.0, dot[1] + 5.0, 6.0, 6.0],
                            fill: tokens::ON_LENS,
                            radii: [3.0; 4],
                            ..UiShape::default()
                        });
                    }
                    let at = rect[0] + 36.0;
                    let wide = kit::text_width_w(&option.label, 13.0, kit::Weight::Medium) + 4.0;
                    put(
                        scene,
                        [at, rect[1], wide.min(rect[2] - 36.0), rect[3]],
                        &option.label,
                        13.0,
                        colors.text,
                        true,
                    );
                    if let Some(tag) = &option.badge {
                        put(
                            scene,
                            [
                                at + wide + 6.0,
                                rect[1],
                                rect[2] - 36.0 - wide - 6.0,
                                rect[3],
                            ],
                            tag,
                            12.0,
                            second,
                            false,
                        );
                    }
                }
            }
            Control::Toggle => {
                let [x, y, w, _] = boxed.control;
                let square = [x, y + 4.0, 16.0, 16.0];
                scene.shape(UiShape {
                    rect: square,
                    fill: if field.on { colors.accent } else { [0; 4] },
                    border: if field.on { colors.accent } else { second },
                    border_width: Some(1.5),
                    radii: [5.0; 4],
                    ..UiShape::default()
                });
                if field.on {
                    let tick = [x + 4.0, y + 12.0];
                    let low = [x + 7.0, y + 15.0];
                    let high = [x + 12.0, y + 9.0];
                    scene.shape(UiShape::stroke(tick, low, 1.6, tokens::ON_LENS));
                    scene.shape(UiShape::stroke(low, high, 1.6, tokens::ON_LENS));
                }
                if focused {
                    kit::focus_ring(scene, square, colors);
                }
                put(
                    scene,
                    [x + 24.0, y, w - 24.0, 24.0],
                    &field.label,
                    13.0,
                    colors.text,
                    false,
                );
            }
            _ => {
                let rect = boxed.control;
                let border = if field.error.is_some() {
                    colors.danger
                } else if focused {
                    colors.accent
                } else {
                    [0; 4]
                };
                scene.shape(UiShape {
                    rect,
                    fill: tokens::tray(colors.dark),
                    border,
                    border_width: Some(if border == [0; 4] { 0.0 } else { 1.5 }),
                    radii: [9.0; 4],
                    ..UiShape::default()
                });
                let Some(area) = form_ui::text_area(form, boxed) else {
                    continue;
                };
                let preedit = if focused { app.preedit.as_str() } else { "" };
                let empty = field.text.is_empty() && preedit.is_empty();
                if let Some(hint) = field.placeholder.as_deref().filter(|_| empty) {
                    let text = UiText {
                        rect: area.rect,
                        color: colors.text,
                        size: 13.0,
                        mono: true,
                        caret: focused,
                        caret_index: focused.then_some(0),
                        ..UiText::default()
                    };
                    scene.caret_and_hint(text, hint, second);
                    continue;
                }
                let wash = tokens::accent_tint(tokens::tray(colors.dark), colors.accent);
                form_ui::edited_text(
                    scene,
                    area,
                    form,
                    field,
                    focused,
                    preedit,
                    colors.text,
                    wash,
                );
            }
        }
    }
    scene.shape(UiShape {
        rect: [px, py + ph - FOOT, pw, 0.5],
        fill: tokens::line(colors.dark),
        ..UiShape::default()
    });
    let pointer = app.logical_pointer();
    let button = |scene: &mut UiScene, rect: UiRect, label: &str, kind, stop: usize| {
        kit::pill_button(
            scene,
            rect,
            label,
            kind,
            ButtonState {
                hot: crate::app::scene::contains(rect, pointer),
                focused: form.focus == stop,
                ..ButtonState::default()
            },
            None,
            colors,
        );
    };
    button(
        scene,
        plan.layout.cancel,
        &form.cancel,
        ButtonKind::Plain,
        form.cancel_stop(),
    );
    if let (Some(rect), Some(label), Some(stop)) = (plan.layout.also, &form.also, form.also_stop())
    {
        button(scene, rect, label, ButtonKind::Secondary, stop);
    }
    button(
        scene,
        plan.layout.run,
        &form.submit,
        ButtonKind::Primary,
        form.submit_stop(),
    );
}
