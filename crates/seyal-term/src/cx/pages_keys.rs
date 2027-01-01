//! The SSH Keys list and the selected key’s usage and actions.

use super::*;

const SHOW_USAGE: &str = "Show Hosts Using These Keys";
const USAGE_RUNS: &str =
    "Runs ssh -G for each saved host, and with it any Match exec line of your SSH config.";
const USAGE_ASKING: &str = "Asking ssh about your saved hosts\u{2026}";

/// The button that asks which hosts use the keys, and what pressing it runs.
fn usage_lines(app: &App) -> [Line; 1] {
    if app.cx.pages.0.borrow().keys_asking {
        return [Line::new(Body::Quiet(USAGE_ASKING.to_owned()))];
    }
    let show = Control::new(Cmd::ShowUsage, SHOW_USAGE, Look::Button);
    [Line::new(Body::Quiet(USAGE_RUNS.to_owned())).with(show)]
}

const PATH_OMITTED: &str = "Some keys are not listed: a path in your SSH config is too long";

pub(super) fn lines(app: &App) -> Vec<Line> {
    let head = |sub: String| Line::new(Body::Head("SSH Keys".into(), sub));
    let (kept, selected) = {
        let state = app.cx.pages.0.borrow();
        (state.keys.clone(), state.selected_key.clone())
    };
    let list = match kept {
        None => {
            return vec![
                head(String::new()),
                Line::new(Body::Quiet(READING_KEYS.to_owned())),
            ];
        }
        Some(Err(why)) => {
            // An older service lists them all the same when asked in full.
            let older = why == keys::OLD_SERVICE;
            let mut lines = vec![head(String::new()), Line::new(Body::Problem(why))];
            if older {
                lines.extend(usage_lines(app));
            }
            return lines;
        }
        Some(Ok(list)) => list,
    };
    let sub = if list.dir.is_empty() {
        String::new()
    } else {
        format!("in {}", list.dir)
    };
    let create = Control::new(Cmd::CreateKey, CREATE_KEY, Look::Button);
    let mut lines = vec![head(sub).with(create)];
    let query = app.cx_view_query().to_lowercase();
    let visible: Vec<_> = list
        .keys
        .iter()
        .filter(|key| {
            query
                .split_whitespace()
                .all(|word| key.name.to_lowercase().contains(word))
        })
        .collect();
    let selected = selected
        .as_ref()
        .and_then(|file| visible.iter().find(|key| &key.file == file).copied())
        .or_else(|| visible.first().copied());
    lines.extend(
        visible
            .iter()
            .map(|key| key_line(key, selected == Some(*key))),
    );
    if visible.is_empty() {
        let words = if list.keys.is_empty() {
            "No keys found."
        } else {
            "No key matches what you typed."
        };
        lines.push(Line::new(Body::Quiet(words.into())));
    }
    // Core counts both reasons together.
    if list.omitted > 0 {
        let (keys, are, their) = match list.omitted {
            1 => ("key", "is", "its path is"),
            _ => ("keys", "are", "their paths are"),
        };
        lines.push(Line::new(Body::Quiet(format!(
            "{} more {keys} {are} not listed: too many keys, or {their} too long",
            list.omitted
        ))));
    }
    if list.unshown > 0 {
        lines.push(Line::new(Body::Quiet(format!(
            "{} not listed: a path holds characters that cannot be shown",
            match list.unshown {
                1 => "1 key is".to_owned(),
                n => format!("{n} keys are"),
            }
        ))));
    }
    if list.path_omitted {
        lines.push(Line::new(Body::Quiet(PATH_OMITTED.to_owned())));
    }
    if list.keys.iter().any(|key| key.usage_unasked) {
        lines.extend(usage_lines(app));
    }
    lines.push(Line::new(Body::Quiet(KEYS_NOTE.to_owned())));
    if let Some(key) = selected {
        lines.extend(details(key));
    }
    lines
}

fn key_line(key: &KeyRow, selected: bool) -> Line {
    let state = keys::state_word(key);
    let used = keys::used_by(key);
    let agent = keys::agent_words(key);
    let detail = match (used.is_empty(), agent.is_empty()) {
        (_, true) => used,
        (true, false) => agent.to_owned(),
        (false, false) => format!("{used} \u{b7} {agent}"),
    };
    let line = Line::new(Body::Key {
        selected,
        name: key.name.clone(),
        state: state.to_owned(),
        detail,
        servers: keys::servers_words(key),
    });
    let file = key.file.clone();
    let menu = |file: String| {
        let spoken = format!("Key actions: {}", key.name);
        Control::new(Cmd::KeyMenu(file), "\u{b7}\u{b7}\u{b7}", Look::Dots).said(spoken)
    };
    let line = if state == "No passphrase" {
        line.with(menu(file))
    } else if key.in_agent {
        let spoken = format!("{INSTALL}: {}", key.name);
        line.with(Control::new(Cmd::PickInstall(file), INSTALL, Look::Button).said(spoken))
    } else {
        let spoken = format!("{LOAD}: {}", key.name);
        line.with(Control::new(Cmd::Load(file), LOAD, Look::Button).said(spoken))
    };
    let select = Control::new(Cmd::SelectKey(key.file.clone()), "", Look::KeyRow)
        .said(format!("Select {}", key.name));
    line.with(select)
}

fn details(key: &KeyRow) -> Vec<Line> {
    let summary = key.kind.as_ref().map_or_else(
        || keys::state_word(key).to_owned(),
        |kind| format!("{kind} · {}", keys::state_word(key)),
    );
    let mut lines = vec![Line::new(Body::KeyDetails(key.name.clone(), summary))];
    let mut actions = Line::new(Body::KeyActions);
    if key.public_ready {
        actions = actions.with(Control::new(
            Cmd::CopyPublicKey(key.file.clone()),
            "Copy Public Key",
            Look::Primary,
        ));
    }
    actions = actions.with(Control::new(
        Cmd::KeyInstall(key.file.clone()),
        "Add to a Server…",
        Look::Button,
    ));
    lines.push(actions);
    if !key.public_ready {
        let reason = key
            .public_copy_unavailable
            .as_deref()
            .unwrap_or("No companion .pub file was reported.");
        lines.push(Line::new(Body::Quiet(format!(
            "Copy unavailable. {reason}"
        ))));
    }
    lines.push(Line::new(Body::Group("Servers that use it".into())));
    if key.hosts == 0 {
        let reason = if key.usage_unasked {
            "Use Show Hosts Using These Keys to check."
        } else if key.hosts_unread {
            "Some servers could not be checked."
        } else {
            "No saved server uses this key."
        };
        lines.push(Line::new(Body::Quiet(reason.into())));
    } else {
        lines.extend(
            key.servers
                .iter()
                .cloned()
                .map(|server| Line::new(Body::KeyServer(server))),
        );
        if key.servers.len() < key.hosts {
            lines.push(Line::new(Body::Quiet(format!(
                "{} more server names unavailable.",
                key.hosts - key.servers.len()
            ))));
        }
        if key.hosts_unread {
            lines.push(Line::new(Body::Quiet(
                "Some servers could not be checked.".into(),
            )));
        }
    }
    lines.push(Line::new(Body::Group("Ready to use".into())));
    let agent = keys::agent_words(key);
    let agent = if agent.is_empty() {
        "Could not check every key agent."
    } else {
        agent
    };
    lines.push(Line::new(Body::Quiet(agent.into())));
    lines
}

pub(super) fn select(app: &mut App, file: String) {
    app.cx.pages.0.borrow_mut().selected_key = Some(file);
    scrolling::go(app, &Scope::Page(Page::Keys), |c| {
        matches!(c.cmd, Cmd::CopyPublicKey(_) | Cmd::KeyInstall(_))
    });
}

pub(super) fn follow(app: &App, rows: &[Vec<Control>], row: usize) {
    if let Some(file) = rows
        .get(row)
        .into_iter()
        .flatten()
        .find_map(|c| match &c.cmd {
            Cmd::SelectKey(file) => Some(file),
            _ => None,
        })
    {
        app.cx.pages.0.borrow_mut().selected_key = Some(file.clone());
    }
}

pub(super) fn menu(app: &mut App, file: String, from: UiRect) {
    let ready = app
        .cx
        .pages
        .0
        .borrow()
        .keys
        .as_ref()
        .and_then(|list| list.as_ref().ok())
        .and_then(|list| list.keys.iter().find(|key| key.file == file))
        .is_some_and(|key| key.public_ready);
    let mut items = vec![
        (LOAD.to_owned(), Cmd::Load(file.clone())),
        (INSTALL.to_owned(), Cmd::PickInstall(file.clone())),
    ];
    if ready {
        items.push(("Copy Public Key".to_owned(), Cmd::CopyPublicKey(file)));
    }
    open_popup(app, "Key actions", items, from);
}
