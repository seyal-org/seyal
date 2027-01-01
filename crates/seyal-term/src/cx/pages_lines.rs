//! The lines and controls of a page or a tab, built from what was read.

use super::*;

fn forward_lines(host: &Host, rows: &[Forward]) -> Vec<Line> {
    let mut lines = Vec::new();
    for row in rows {
        let open = row.state == forwards::State::Open;
        let taken = forwards::port_in_use(row);
        let (word, tone) = match row.state {
            forwards::State::Open => ("Open", Tone::Ok),
            forwards::State::Failed if taken.is_some() => ("Port in use", Tone::Bad),
            forwards::State::Failed if host.lost => ("Lost connection", Tone::Bad),
            forwards::State::Failed => ("Failed", Tone::Bad),
            forwards::State::Closed => ("Off", Tone::Plain),
        };
        let mut line = Line::new(Body::Forward {
            title: row.title.clone(),
            sentence: forwards::route_words(row, &host.label, &host.address),
            word: word.to_owned(),
            tone,
        });
        let switch = match (open, &row.forward_id, &row.rule_id) {
            (true, Some(id), _) => Some(Cmd::Close(id.clone())),
            (false, _, Some(rule)) => Some(Cmd::Open {
                host: host.id.clone(),
                rule: rule.clone(),
            }),
            _ => None,
        };
        if let Some(cmd) = switch {
            let on = if open { "on" } else { "off" };
            let spoken = format!("{}, switch, {on}", row.title);
            line = line.with(Control::new(cmd, "", Look::Switch(open)).said(spoken));
        }
        if row.rule_id.is_some() {
            let cmd = Cmd::ForwardMenu {
                host: host.id.clone(),
                row: Box::new(row.clone()),
            };
            let spoken = format!("Forward actions: {}", row.title);
            line = line.with(Control::new(cmd, "\u{b7}\u{b7}\u{b7}", Look::Dots).said(spoken));
        }
        lines.push(line);
        if row.live.as_ref().is_some_and(|l| l.edited) {
            lines.push(Line::new(Body::Quiet(forwards::EDITED.to_owned())));
        }
        if let Some((port, holder)) = taken {
            let inside = forward_form::this_machine_inside();
            let (before, bold, after) = match holder {
                Some((name, pid)) => (
                    format!("Port {port} on {inside} is held by "),
                    name,
                    format!(", process {pid}. Stop it, or"),
                ),
                None => (
                    format!("Port {port} on {inside} is in use. Stop what holds it, or"),
                    String::new(),
                    String::new(),
                ),
            };
            let cmd = Cmd::Edit {
                host: host.id.clone(),
                row: Box::new(row.clone()),
                port: true,
            };
            lines.push(
                Line::new(Body::Note {
                    before,
                    bold,
                    after,
                })
                .with(Control::new(cmd, "use another port", Look::Link)),
            );
            // The next port nothing holds here, when the rule is a saved one to move.
            let others: Vec<u16> = rows
                .iter()
                .filter_map(|r| r.listen_port)
                .chain(std::iter::once(port))
                .collect();
            if let (Some(rule), Some(next)) = (
                &row.rule_id,
                ports::next_free(port, &others, ports::is_free),
            ) {
                let cmd = Cmd::UsePort {
                    host: host.id.clone(),
                    rule: rule.clone(),
                    port: next,
                };
                let label = format!("Use {next}");
                let spoken = format!("{label}: {}", row.title);
                lines.push(
                    Line::new(Body::Quiet(format!("Port {next} is free on {inside}.")))
                        .with(Control::new(cmd, label, Look::Button).said(spoken)),
                );
            }
        } else if row.state == forwards::State::Failed && host.lost {
            lines.push(Line::new(Body::Problem(format!(
                "The connection to {} was lost. Turn it on to connect again.",
                host.label
            ))));
        } else if row.state == forwards::State::Failed
            && let Some(error) = row.rule["last_error"].as_str()
        {
            lines.push(Line::new(Body::Problem(panels::plain(error, 200))));
        }
    }
    lines
}

/// Whether a forward answers what was typed in the search: every word is in its host's name, its
/// name or its sentence.
fn forward_found(query: &str, host: &Host, row: &Forward) -> bool {
    let sentence = forwards::route_words(row, &host.label, &host.address);
    let hay = format!("{} {} {sentence}", host.label, row.title).to_lowercase();
    query
        .split_whitespace()
        .all(|word| hay.contains(&word.to_lowercase()))
}

pub(super) const NO_FORWARD_MATCH: &str = "No forward matches what you typed.";

fn forwards_lines(data: &Data, only: Option<&str>, query: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let searched = !query.trim().is_empty();
    for host in data
        .hosts
        .iter()
        .filter(|h| only.is_none_or(|id| h.id == id))
    {
        let Some((_, rows)) = data.forwards.iter().find(|(id, _)| *id == host.id) else {
            continue;
        };
        let rows: Vec<Forward> = rows
            .iter()
            .filter(|row| !searched || forward_found(query, host, row))
            .cloned()
            .collect();
        if searched && rows.is_empty() {
            continue;
        }
        if only.is_none() {
            lines.push(Line::new(Body::Group(host.label.clone())));
        }
        lines.extend(forward_lines(host, &rows));
    }
    let new = Control::new(
        Cmd::NewForward(only.map(str::to_owned)),
        NEW_FORWARD,
        Look::Button,
    );
    let none = lines.is_empty();
    if let Some(why) = &data.hosts_problem {
        lines.insert(0, Line::new(Body::Problem(why.clone())));
    }
    if none && data.hosts_problem.is_some() {
        return lines;
    }
    if none && searched {
        lines.push(Line::new(Body::Quiet(NO_FORWARD_MATCH.to_owned())));
        lines.push(Line::new(Body::Footer(FOOTER_NOTE.to_owned())).with(new));
    } else if none {
        let inside = forward_form::this_machine_inside();
        let detail =
            format!("A forward lets {inside} use a port on a host, or the other way round.");
        lines.push(Line::new(Body::Empty(NO_FORWARDS.to_owned(), detail)).with(new));
    } else {
        lines.push(Line::new(Body::Footer(FOOTER_NOTE.to_owned())).with(new));
    }
    lines
}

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

fn key_lines(app: &App) -> Vec<Line> {
    let head = |sub: String| Line::new(Body::Head("SSH Keys".into(), sub));
    let kept = app.cx.pages.0.borrow().keys.clone();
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
    lines.extend(list.keys.iter().map(key_line));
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
    lines
}

fn key_line(key: &KeyRow) -> Line {
    let state = keys::state_word(key);
    let used = keys::used_by(key);
    let agent = keys::agent_words(key);
    let detail = match (used.is_empty(), agent.is_empty()) {
        (_, true) => used,
        (true, false) => agent.to_owned(),
        (false, false) => format!("{used} \u{b7} {agent}"),
    };
    let line = Line::new(Body::Key {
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
    if state == "No passphrase" {
        line.with(menu(file))
    } else if key.in_agent {
        let spoken = format!("{INSTALL}: {}", key.name);
        line.with(Control::new(Cmd::PickInstall(file), INSTALL, Look::Button).said(spoken))
    } else {
        let spoken = format!("{LOAD}: {}", key.name);
        line.with(Control::new(Cmd::Load(file), LOAD, Look::Button).said(spoken))
    }
}

/// Every word of what a record shows that the search field looks in.
fn found(record: &Record, query: &str) -> bool {
    query.is_empty()
        || crate::app::form::fold(&record.host).contains(query)
        || crate::app::form::fold(&record.what).contains(query)
}

fn activity_lines(app: &App, only: Option<&str>) -> Vec<Line> {
    let (typed, caller) = {
        let state = app.cx.pages.0.borrow();
        (state.query.clone(), state.caller)
    };
    let mut tools = Line::new(Body::Tools);
    if only.is_none() {
        let spoken = if typed.is_empty() {
            format!("{FIND}, search field")
        } else {
            format!("{FIND}, search field: {typed}")
        };
        let search = Control::new(Cmd::Search, typed.clone(), Look::Search);
        tools = tools.with(search.said(spoken));
    }
    for (i, word) in CALLERS.iter().enumerate() {
        let on = caller == i as u8;
        let spoken = format!("{word}{}", if on { ", selected" } else { "" });
        let segment = Control::new(Cmd::Caller(i as u8), *word, Look::Segment(on));
        tools = tools.with(segment.said(spoken));
    }
    tools = tools.with(Control::new(Cmd::Export, EXPORT, Look::Button));
    let mut lines = vec![tools];
    let Some(read) = reads::kept_activity(app, only) else {
        lines.push(Line::new(Body::Quiet(READING.to_owned())));
        return lines;
    };
    if let Some(why) = &read.problem {
        lines.push(Line::new(Body::Problem(why.clone())));
    }
    let now = now_ms();
    let query = crate::app::form::fold(&typed);
    let grants = reads::kept(app).map(|data| data.grants.clone());
    let records = activity::page_lines(&read.reply, &labels(&grants.unwrap_or_default()));
    let damaged = read.reply["damaged"].as_u64().unwrap_or(0);
    for record in records.iter().filter(|r| found(r, &query)) {
        let age = hosts::ago(record.time_ms, now);
        lines.push(Line::new(Body::Record(Box::new(record.clone()), age)));
    }
    let listed = lines.iter().any(|l| matches!(l.body, Body::Record(..)));
    // Only the newest are loaded: the search looks in those, and both say so.
    let loaded = read.reply["entries"].as_array().map_or(0, Vec::len);
    let total = read.reply["total"].as_u64().unwrap_or(0);
    let cut = (total > loaded as u64).then(|| format!("the newest {loaded} of {total}"));
    if let Some(cut) = &cut
        && listed
    {
        lines.insert(1, Line::new(Body::Quiet(format!("Showing {cut}"))));
    }
    // A record that could not be read says so, never that nothing ran.
    if !listed && (read.problem.is_none() || !records.is_empty()) {
        let words = if records.is_empty() {
            NOTHING_RAN.to_owned()
        } else {
            cut.map_or_else(
                || "Nothing matches.".to_owned(),
                |cut| format!("Nothing matches in {cut}."),
            )
        };
        lines.push(Line::new(Body::Quiet(words)));
    }
    if damaged > 0 {
        lines.push(Line::new(Body::Quiet(match damaged {
            1 => "1 record could not be read".to_owned(),
            n => format!("{n} records could not be read"),
        })));
    }
    lines
}

fn agent_line(at: &str, row: agents::Row) -> Line {
    let spoken = format!("{STOP}: {}", row.label);
    let cmd = Cmd::Stop {
        token: row.token_id,
        label: row.label.clone(),
        at: at.to_owned(),
    };
    Line::new(Body::Agent {
        label: row.label,
        detail: row.detail,
    })
    .with(Control::new(cmd, STOP, Look::Danger).said(spoken))
}

fn agent_lines(data: &Data, only: Option<&str>) -> Vec<Line> {
    let now = now_ms() / 1000;
    let mut lines = Vec::new();
    match only {
        Some(id) => {
            let host = data.hosts.iter().find(|h| h.id == id);
            let user = host.map_or("", |h| h.user.as_str());
            let guarded = host.is_some_and(|h| h.protected);
            let rows = agents::host_rows(&data.grants, id, user, guarded, now);
            lines.extend(rows.into_iter().map(|row| agent_line(id, row)));
        }
        None => {
            let hosts: Vec<agents::Saved<'_>> = data
                .hosts
                .iter()
                .map(|h| agents::Saved {
                    id: &h.id,
                    label: &h.label,
                    user: &h.user,
                    address: &h.address,
                    protected: h.protected,
                })
                .collect();
            let unread = data.hosts_unread;
            let protection = data.protection.as_ref();
            for group in agents::page_groups(&data.grants, &hosts, protection, unread, now) {
                lines.push(Line::new(Body::Group(group.title)));
                let key = group.key;
                lines.extend(group.rows.into_iter().map(|row| agent_line(&key, row)));
            }
        }
    }
    let none = lines.is_empty();
    if let Some(why) = data.grants_problem.as_ref().or(data.hosts_problem.as_ref()) {
        lines.insert(0, Line::new(Body::Problem(why.clone())));
    }
    // Only grants read now can say that nobody has access.
    if none && data.grants_known && data.grants_problem.is_none() {
        let what = match only {
            Some(_) => "this host",
            None => "your hosts or Kubernetes contexts",
        };
        let mac = crate::app::cx::forward_form::this_machine_inside();
        let words = format!("{NO_AGENT} on {mac} can reach {what}.");
        lines.push(Line::new(Body::Quiet(words)));
    }
    // A pane is not a host of a grant: said beside what the grants reach, once they are read.
    if data.grants_known {
        lines.push(Line::new(Body::Quiet(PANES_TOO.to_owned())));
        lines.push(Line::new(Body::Quiet(ELSEWHERE.to_owned())));
    }
    lines
}

pub(super) fn lines(app: &App, scope: &Scope) -> Vec<Line> {
    let mut lines = Vec::new();
    if let Scope::Page(page @ (Page::Forwards | Page::Agents)) = scope {
        lines.push(Line::new(Body::Head(name(page).to_owned(), String::new())));
    }
    if let Some(why) = app.cx.pages.0.borrow().error.clone() {
        lines.push(Line::new(Body::Problem(why)));
    }
    let only = scope.host();
    let data = reads::kept(app);
    let reading = || Line::new(Body::Quiet(READING.to_owned()));
    match (scope.section(), &data) {
        (Some(Tab::Activity), _) => lines.extend(activity_lines(app, only)),
        // Nothing is said about forwards or access before they were read once.
        (Some(_), None) => lines.push(reading()),
        (Some(Tab::Forwards), Some(data)) => {
            // The search box of the page; a host's own tab has none.
            let query = if only.is_none() {
                app.cx_view_query()
            } else {
                ""
            };
            lines.extend(forwards_lines(data, only, query));
        }
        (Some(Tab::Agents), Some(data)) => lines.extend(agent_lines(data, only)),
        (None, _) if matches!(scope, Scope::Page(Page::Keys)) => lines.extend(key_lines(app)),
        (None, _) => {}
    }
    // Last, so that no row moves under the pointer.
    if scope.section().is_some() && reads::updating(app, scope) {
        lines.push(Line::new(Body::Quiet(UPDATING.to_owned())));
    }
    lines
}
