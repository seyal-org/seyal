//! What a screen reader is told about Quick Connect, and its presses.

use super::super::{A11Y_QUICK, panels};
use super::draw::*;
use super::rows;
use super::{App, Item, TITLE, items, selected};

/// The node ids of this card: fixed ones, then eight per line of the list.
const FIELD_ID: u64 = A11Y_QUICK + 1;
const NEW_ID: u64 = A11Y_QUICK + 2;
const MANAGE_ID: u64 = A11Y_QUICK + 3;
const SAVE_ID: u64 = A11Y_QUICK + 4;
const CHOOSE_ID: u64 = A11Y_QUICK + 5;
const LINES_ID: u64 = A11Y_QUICK + 0x100;
const STRIDE: u64 = 8;

pub(in super::super) fn accessible(app: &App) -> panels::AccessiblePanel {
    let list = items(app);
    let chosen = selected(app, &list).map(|(line, _)| line);
    let focus = app.cx.quick.focus;
    let link = super::link_focused(app, &list);
    let typed = &app.cx.quick.field;
    let field = if let Some(words) = super::flow::spoken(app) {
        format!("{words} {typed}").trim_end().to_owned()
    } else if typed.is_empty() {
        format!("{TITLE}, search field")
    } else {
        format!("{TITLE}, search field: {typed}")
    };
    let mut out = vec![(FIELD_ID, field, false)];
    if let Some(error) = &app.cx.quick.error {
        out.push((FIELD_ID + 0x20, error.clone(), false));
    }
    for (i, item) in list.iter().enumerate() {
        let id = LINES_ID + i as u64 * STRIDE;
        let mut say = |id: u64, text: String| out.push((id, text, false));
        match item {
            Item::Caption(title) => say(id, format!("{title}, heading")),
            Item::ConfigCaption(path) => {
                say(id, format!("{}, {path}, heading", rows::FROM_CONFIG));
            }
            Item::ReadAs(chips) => say(id, format!("{READ_AS} {}", chips.join(", "))),
            Item::Message(text) => say(id, text.clone()),
            Item::Reading => say(id, rows::READING.into()),
            Item::Note => {
                say(id, rows::NOTE.into());
                say(SAVE_ID, rows::SAVE_THESE.into());
            }
            Item::Empty => {
                say(
                    id,
                    format!("{HEADING}. {EXAMPLE_BEFORE}{EXAMPLE}{EXAMPLE_AFTER} {COME_BACK}"),
                );
                say(CHOOSE_ID, CHOOSE.into());
            }
            Item::Rule => {}
            Item::Row(row) => {
                let here = chosen == Some(i);
                out.push((
                    id,
                    row.spoken.clone(),
                    here && focus.is_none() && link.is_none(),
                ));
                if !row.buttons_below || expanded(row, here, app.cx.quick.held.as_ref()) {
                    for (k, button) in row.buttons.iter().enumerate() {
                        out.push((
                            id + 1 + k as u64,
                            format!("{}: {}", button.label(), row.title),
                            here && focus == row.buttons.get(k).copied() && link.is_none(),
                        ));
                    }
                }
            }
        }
    }
    // The empty card's one `New Host…` is its button.
    // A pill's level has no links under it.
    if !app.scopes.pilled() {
        out.push((NEW_ID, NEW_HOST.into(), false));
    }
    if !list.contains(&Item::Empty) && !app.scopes.pilled() {
        out.push((MANAGE_ID, MANAGE.into(), false));
    }
    let control = link.as_ref().and_then(|hit| match hit {
        Hit::NewHost => Some(NEW_ID),
        Hit::Manage => Some(MANAGE_ID),
        Hit::ChooseConfig => Some(CHOOSE_ID),
        Hit::SaveThese => Some(SAVE_ID),
        _ => None,
    });
    for row in &mut out {
        row.2 |= Some(row.0) == control;
    }
    app.cx.ids.bind(&mut out, keys(app));
    panels::AccessiblePanel {
        id: A11Y_QUICK,
        label: TITLE.into(),
        rows: out,
    }
}

/// The rows of the list and their buttons, by what they open.
fn keys(app: &App) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for (i, item) in items(app).iter().enumerate() {
        let id = LINES_ID + i as u64 * STRIDE;
        if let Item::Row(row) = item {
            out.push((id, format!("quick {:?}", row.target)));
            for (k, button) in row.buttons.iter().enumerate() {
                let key = format!("quick {:?} {button:?}", row.target);
                out.push((id + 1 + k as u64, key));
            }
        }
    }
    out
}

pub(in super::super) fn accessible_click(app: &mut App, node: accesskit::NodeId) {
    // Its target where it is now, else nothing.
    let Some(at) = app.cx.ids.place(node.0, keys(app)) else {
        return;
    };
    let node = accesskit::NodeId(at);
    let fixed = match node.0 {
        NEW_ID => Some(Hit::NewHost),
        MANAGE_ID => Some(Hit::Manage),
        SAVE_ID => Some(Hit::SaveThese),
        CHOOSE_ID => Some(Hit::ChooseConfig),
        _ => None,
    };
    let at = fixed.or_else(|| {
        let slot = node.0.checked_sub(LINES_ID)?;
        let list = items(app);
        let Item::Row(row) = list.get((slot / STRIDE) as usize)? else {
            return None;
        };
        Some(match (slot % STRIDE).checked_sub(1) {
            None => Hit::Row(row.target.clone()),
            Some(k) => Hit::Button(row.target.clone(), *row.buttons.get(k as usize)?),
        })
    });
    if let Some(at) = at {
        super::act::hit(app, at);
    }
}
