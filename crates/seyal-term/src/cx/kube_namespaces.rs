//! Namespace choices for the selected context. The shared field editor remains usable while
//! the picker reads or after a read fails.

use super::*;

pub(super) const ACTION: &str = "kube.namespaces";
pub(super) const CHEVRON: f32 = 30.0;
pub(super) const ROW_HEIGHT: f32 = 30.0;
const MAX_VISIBLE: usize = 8;
const MAX_RECENT: usize = 8;
const MAX_LISTED: usize = 300;
const READING: &str = "Reading namespaces…";
const FORBIDDEN: &str = "Not allowed to list namespaces. You can type a namespace.";
const FAILED: &str = "Couldn’t list namespaces. You can type a namespace.";
pub(super) const LOOKUP: &str = "Look Up Namespaces";

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Choice {
    Namespace(String),
    Lookup,
}

impl Choice {
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Namespace(name) => name,
            Self::Lookup => LOOKUP,
        }
    }
}

pub(super) enum Read {
    Waiting(u64),
    Listed { names: Vec<String>, omitted: u64 },
    Failed(&'static str),
}

pub(super) fn chevron_area([x, y, w, h]: UiRect) -> UiRect {
    let width = w.clamp(0.0, CHEVRON);
    [x + w - width, y, width, h]
}

fn read_for<'a>(state: &'a Inner, context: &Context) -> Option<&'a Read> {
    state
        .namespace_read
        .as_ref()
        .filter(|(name, _)| *name == context.name)
        .map(|(_, read)| read)
}

pub(super) fn status(app: &App, context: &Context) -> Option<String> {
    let state = app.cx.kube.0.borrow();
    match read_for(&state, context)? {
        Read::Waiting(_) if state.suggesting.is_some() => Some(READING.to_owned()),
        Read::Failed(why) => Some((*why).to_owned()),
        Read::Listed { omitted, .. } if *omitted > 0 => Some(format!(
            "{omitted} more not shown. You can type a namespace."
        )),
        Read::Listed { names, .. } if names.is_empty() => {
            Some("No namespaces were listed. You can type a namespace.".to_owned())
        }
        _ => None,
    }
}

/// The context's default, recently used namespaces, then the remaining listed names.
pub(super) fn suggestions(app: &App, context: &Context) -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut out = vec![(own_namespace(context).to_owned(), "Default".to_owned())];
    let state = app.cx.kube.0.borrow();
    for recent in state.recent.iter().filter(|r| r.context == context.name) {
        let used = format!("Used {}", hosts::ago(recent.last_ms, now));
        if let Some(there) = out.iter_mut().find(|(n, _)| *n == recent.namespace) {
            if there.1 == "Default" {
                there.1 = used;
            }
        } else if out.len() < MAX_RECENT {
            out.push((recent.namespace.clone(), used));
        }
    }
    if let Some(Read::Listed { names, .. }) = read_for(&state, context) {
        let local = out.len();
        for name in names {
            if !out[..local].iter().any(|(seen, _)| seen == name) {
                out.push((name.clone(), String::new()));
            }
        }
    }
    out
}

pub(super) fn choices(app: &App, context: &Context) -> Vec<(Choice, String)> {
    let mut rows: Vec<_> = suggestions(app, context)
        .into_iter()
        .map(|(name, note)| (Choice::Namespace(name), note))
        .collect();
    if !requested(&app.cx.kube.0.borrow(), context) {
        rows.push((Choice::Lookup, String::new()));
    }
    rows
}

pub(super) fn answered(app: &mut App, value: &Value) -> bool {
    let Some(context) = selected(app) else {
        return true;
    };
    let mut state = app.cx.kube.0.borrow_mut();
    let Some(Read::Waiting(n)) = read_for(&state, &context) else {
        return true;
    };
    if !super::super::requests::answers(value, "namespaces", *n) {
        return true;
    }
    let read = if value["error"]["code"] == "namespaces_forbidden" {
        Read::Failed(FORBIDDEN)
    } else if value.get("error").is_some() || value["context"] != context.name {
        Read::Failed(FAILED)
    } else if let Some(items) = value["namespaces"].as_array() {
        let mut names: Vec<_> = items
            .iter()
            .take(MAX_LISTED)
            .filter_map(Value::as_str)
            .filter(|name| pods::namespace_ok(name))
            .map(str::to_owned)
            .collect();
        names.sort_unstable();
        names.dedup();
        let omitted = value["omitted"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(items.len().saturating_sub(MAX_LISTED) as u64);
        Read::Listed { names, omitted }
    } else {
        Read::Failed(FAILED)
    };
    let failure = match read {
        Read::Failed(why) if state.suggesting.take().is_some() => Some(why),
        _ => None,
    };
    state.namespace_read = Some((context.name, read));
    drop(state);
    if let Some(why) = failure {
        app.announce(why.to_owned());
    }
    redraw(app);
    true
}

/// A field click or Down offers choices. Only activating the lookup row can start a read.
pub(super) fn open_suggestions(app: &App) {
    let Some(context) = selected(app) else {
        return;
    };
    app.cx.kube.0.borrow_mut().suggesting =
        Some(Choice::Namespace(own_namespace(&context).to_owned()));
}

pub(super) fn toggle(app: &mut App) {
    if app.cx.kube.0.borrow_mut().suggesting.take().is_some() {
        return;
    }
    focus_on(app, Focus::Namespace);
    open_suggestions(app);
}

fn requested(state: &Inner, context: &Context) -> bool {
    matches!(
        read_for(state, context),
        Some(Read::Waiting(_) | Read::Listed { .. })
    )
}

fn request(app: &mut App, context: &Context) {
    let mut state = app.cx.kube.0.borrow_mut();
    if requested(&state, context) {
        return;
    }
    let n = super::super::requests::next();
    state.namespace_read = Some((context.name.clone(), Read::Waiting(n)));
    state.suggesting = Some(Choice::Namespace(own_namespace(context).to_owned()));
    drop(state);
    launch_asked(
        app,
        ACTION,
        json!({"context": context.name}),
        super::super::requests::tag("namespaces", n),
    );
}

pub(super) fn move_selection(app: &App, all: &[(Choice, String)], step: isize) {
    let mut state = app.cx.kube.0.borrow_mut();
    let at = all
        .iter()
        .position(|s| state.suggesting.as_ref() == Some(&s.0));
    let last = all.len().saturating_sub(1);
    let next = at.map_or_else(
        || if step < 0 { last } else { 0 },
        |at| at.saturating_add_signed(step).min(last),
    );
    state.suggesting = all.get(next).map(|s| s.0.clone());
}

pub(super) fn visible_choices(app: &App, context: &Context, room: f32) -> std::ops::Range<usize> {
    let all = choices(app, context);
    let cap = ((room / ROW_HEIGHT).floor() as usize).min(MAX_VISIBLE);
    let state = app.cx.kube.0.borrow();
    let lit = all
        .iter()
        .position(|s| state.suggesting.as_ref() == Some(&s.0));
    let start = lit.unwrap_or(0).saturating_add(1).saturating_sub(cap);
    start..(start + cap).min(all.len())
}

pub(super) fn suggest_key(app: &mut App, key: &WinitKey) -> bool {
    let Some(lit) = app.cx.kube.0.borrow().suggesting.clone() else {
        return false;
    };
    let Some(context) = selected(app) else {
        return false;
    };
    let all = choices(app, &context);
    match key {
        WinitKey::Named(NamedKey::ArrowDown) => move_selection(app, &all, 1),
        WinitKey::Named(NamedKey::ArrowUp) => move_selection(app, &all, -1),
        WinitKey::Named(NamedKey::Enter) => {
            activate(app, all.into_iter().find(|s| s.0 == lit).map(|s| s.0));
        }
        WinitKey::Named(NamedKey::Escape) => app.cx.kube.0.borrow_mut().suggesting = None,
        _ => return false,
    }
    redraw(app);
    true
}

pub(super) fn activate(app: &mut App, choice: Option<Choice>) {
    match choice {
        Some(Choice::Lookup) => {
            if let Some(context) = selected(app) {
                request(app, &context);
            }
            redraw(app);
        }
        Some(Choice::Namespace(name)) => pick(app, Some(name)),
        None => pick(app, None),
    }
}

pub(super) fn pick(app: &mut App, name: Option<String>) {
    if let Some((context, name)) = selected(app).zip(name) {
        let mut value = namespace(app, &context);
        namespace_editor(&mut app.cx.kube.0.borrow_mut(), &context, &mut value).apply(
            &mut value,
            EditCommand::SelectAll,
            4 * NAMESPACE_LIMIT,
        );
        replace_namespace(app, &context, value, &name);
    } else {
        let mut state = app.cx.kube.0.borrow_mut();
        state.suggesting = None;
        state.error = None;
    }
    redraw(app);
}
