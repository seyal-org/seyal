//! What the pages read: hosts, forwards, grants and the record of remote activity. A page draws
//! what was read last. The reads go to the window's worker with a request number, never from
//! drawing; an answer of an older request is dropped, and a failure keeps what was read and says
//! so.

use super::*;

/// The record of remote activity as read for one caller filter and host.
pub(super) struct Activity {
    pub(super) caller: u8,
    pub(super) host: Option<String>,
    /// The last answer of `activity.remote_list`; `null` when none ever answered.
    pub(super) reply: Value,
    pub(super) problem: Option<String>,
}

/// One answer of a round: the action, the host it was for, and what Core said.
struct Part {
    name: String,
    host: Option<String>,
    reply: Value,
}

/// The reads of hosts, forwards and grants that are out together.
pub(super) struct Round {
    n: u64,
    out: usize,
    parts: Vec<Part>,
    /// Rules and forwards are asked host by host, these still to ask.
    per_host: bool,
    todo: Vec<String>,
}

/// The most hosts asked at once, so that the window's action queue is never filled.
const AT_ONCE: usize = 16;

/// `reply` as a call would have returned it.
fn result(reply: &Value) -> crate::app::backend::CallResult {
    match reply.get("error") {
        Some(error) => Err(seyal_protocol::ErrorBody::new(
            error["code"].as_str().unwrap_or("internal"),
            error["message"].as_str().unwrap_or(""),
        )),
        None => Ok(reply.clone()),
    }
}

/// What was read last, if anything was.
pub(super) fn kept(app: &App) -> Option<Rc<Data>> {
    app.cx.pages.0.borrow().data.clone()
}

/// The record kept for the filter and host the page shows now.
pub(super) fn kept_activity(app: &App, host: Option<&str>) -> Option<Rc<Activity>> {
    let state = app.cx.pages.0.borrow();
    state
        .activity
        .clone()
        .filter(|kept| kept.caller == state.caller && kept.host.as_deref() == host)
}

/// Whether what `scope` shows is being read again.
pub(super) fn updating(app: &App, scope: &Scope) -> bool {
    let state = app.cx.pages.0.borrow();
    match scope.section() {
        Some(Tab::Activity) => state.activity_out.is_some() && state.activity.is_some(),
        _ => state.round.is_some() && state.data.is_some(),
    }
}

/// The hosts whose rules and forwards are listed.
fn forwarding(list: &Value) -> Vec<String> {
    parse_hosts(list)
        .into_iter()
        .filter(|h| h.forward_rules != 0 || h.forwards_open != 0)
        .map(|h| h.id)
        .collect()
}

/// The records as they stand, from what `call` answers. What a failed call would have said is
/// kept from `before`, with why.
fn assemble(
    before: Option<&Data>,
    mut call: impl FnMut(&str, Value) -> crate::app::backend::CallResult,
) -> Data {
    let mut data = before.cloned().unwrap_or_default();
    (data.hosts_problem, data.grants_problem) = (None, None);
    (data.hosts_unread, data.labels_unread) = (false, false);
    match call("token.list", json!({})) {
        Ok(grants) => (data.grants, data.grants_known) = (grants, true),
        Err(e) => data.grants_problem = Some(super::super::unread("what agents can reach", &e)),
    }
    // What is read stands until it is read again; with no answer nothing is known.
    match call("connections.environments", json!({}))
        .ok()
        .and_then(|reply| agents::Protection::parse(&reply))
    {
        Some(protection) => data.protection = Some(protection),
        None => data.labels_unread = true,
    }
    let list = match call("host.list", json!({})) {
        Ok(list) => list,
        Err(e) => {
            data.hosts_problem = Some(super::super::unread("your saved hosts", &e));
            data.hosts_unread = true;
            return data;
        }
    };
    let users = hosts::hosts_from(&list);
    let known = std::mem::take(&mut data.forwards);
    let listed = forwarding(&list);
    data.hosts.clear();
    for entry in &parse_hosts(&list) {
        let more = users.iter().find(|h| h.id == entry.id);
        data.hosts.push(Host {
            id: entry.id.clone(),
            label: entry.label.clone(),
            user: more.and_then(|h| h.user.clone()).unwrap_or_default(),
            address: more.map(|h| h.host.clone()).unwrap_or_default(),
            connected: entry.link == Link::Connected,
            failed: matches!(entry.link, Link::Failed | Link::KeyRejected),
            lost: entry.link == Link::Lost,
            protected: more
                .and_then(|h| h.env.as_ref())
                .is_some_and(|env| env.protected),
        });
        if !listed.contains(&entry.id) {
            continue;
        }
        let rules = call("forward.rule_list", json!({"host_id": entry.id}));
        let open = call("forward.list", json!({"host_id": entry.id}));
        let rows = match (rules, open) {
            (Ok(rules), Ok(open)) => forwards::parse_rows(&rules, &open),
            (Err(e), _) | (_, Err(e)) => {
                data.hosts_problem = Some(super::super::unread("the forwards", &e));
                known
                    .iter()
                    .find(|(id, _)| *id == entry.id)
                    .map_or_else(Vec::new, |(_, rows)| rows.clone())
            }
        };
        if !rows.is_empty() {
            data.forwards.push((entry.id.clone(), rows));
        }
    }
    data
}

fn keep(app: &App, mut data: Data) -> Rc<Data> {
    let mut state = app.cx.pages.0.borrow_mut();
    for (host, rows) in &data.forwards {
        let other_ports: Vec<_> = rows.iter().filter_map(|row| row.listen_port).collect();
        for row in rows {
            let (Some(rule), Some((taken, _))) = (&row.rule_id, forwards::port_in_use(row)) else {
                continue;
            };
            let key = (host.clone(), rule.clone(), taken);
            let suggestion = state
                .data
                .as_ref()
                .and_then(|previous| previous.port_suggestions.get(&key).copied())
                .unwrap_or_else(|| ports::next_free(taken, &other_ports, ports::is_free));
            data.port_suggestions.insert(key, suggestion);
        }
    }
    let data = Rc::new(data);
    if data.hosts_problem.is_some() || data.grants_problem.is_some() || data.labels_unread {
        state.retry = Some(Instant::now() + super::super::READ_RETRY);
    }
    state.data = Some(data.clone());
    data
}

/// `offered` was refused (taken since it was drawn): it is not offered again, and the next port
/// nothing holds is found once and kept, so that drawing never looks again.
pub(super) fn retire_port(app: &App, host: &str, rule: &str, offered: u16) {
    let mut state = app.cx.pages.0.borrow_mut();
    let Some(data) = state.data.as_mut().map(Rc::make_mut) else {
        return;
    };
    let other_ports: Vec<u16> = data
        .forwards
        .iter()
        .filter(|(id, _)| id == host)
        .flat_map(|(_, rows)| rows.iter().filter_map(|row| row.listen_port))
        .collect();
    for (key, suggestion) in &mut data.port_suggestions {
        if key.0 == host && key.1 == rule && *suggestion == Some(offered) {
            let mut skip = other_ports.clone();
            skip.push(offered);
            *suggestion = ports::next_free(offered, &skip, ports::is_free);
        }
    }
}

/// The records as they are now, for a press or an answer that acts on them: what is kept, or
/// read at once when that is missing, old or being read again. Never used to draw.
pub(super) fn current(app: &App) -> Rc<Data> {
    let (before, stale) = {
        let state = app.cx.pages.0.borrow();
        (state.data.clone(), state.stale || state.round.is_some())
    };
    if let Some(before) = &before
        && !stale
    {
        return before.clone();
    }
    let data = assemble(before.as_deref(), |name, params| call(app, name, params));
    {
        let mut state = app.cx.pages.0.borrow_mut();
        // A read that is out is older than this one.
        (state.stale, state.round) = (false, None);
    }
    keep(app, data)
}

fn ask(app: &mut App, name: &str, params: Value, n: u64) {
    let mut asked = super::super::requests::tag("pages", n);
    if let Some(host) = params["host_id"].as_str() {
        asked["host"] = json!(host);
    }
    #[cfg(test)]
    if tests::read(app, name, &params, &asked) {
        return;
    }
    launch_asked(app, name, params, asked);
}

fn read_records(app: &mut App) {
    let n = super::super::requests::next();
    let per_host = {
        let mut state = app.cx.pages.0.borrow_mut();
        if state.round.is_some() || state.data.is_some() && !state.stale {
            return;
        }
        state.stale = false;
        let per_host = state.per_host;
        state.round = Some(Round {
            n,
            out: if per_host { 3 } else { 5 },
            parts: Vec::new(),
            per_host: false,
            todo: Vec::new(),
        });
        per_host
    };
    ask(app, "token.list", json!({}), n);
    ask(app, "connections.environments", json!({}), n);
    ask(app, "host.list", json!({}), n);
    if !per_host {
        ask(app, "forward.rule_list", json!({}), n);
        ask(app, "forward.list", json!({}), n);
    }
}

fn read_activity(app: &mut App, host: Option<&str>) {
    let n = super::super::requests::next();
    let caller = {
        let mut state = app.cx.pages.0.borrow_mut();
        let caller = state.caller;
        let same = |c: u8, h: &Option<String>| c == caller && h.as_deref() == host;
        let out = state.activity_out.as_ref();
        let fresh = !state.activity_stale
            && state
                .activity
                .as_ref()
                .is_some_and(|k| same(k.caller, &k.host));
        if fresh || out.is_some_and(|(_, c, h)| same(*c, h)) {
            return;
        }
        state.activity_stale = false;
        state.activity_out = Some((n, caller, host.map(str::to_owned)));
        caller
    };
    let mut params = caller_param(caller, host);
    params["limit"] = json!(RECORDS);
    let asked = super::super::requests::tag("pages", n);
    #[cfg(test)]
    if tests::read(app, "activity.remote_list", &params, &asked) {
        return;
    }
    launch_asked(app, "activity.remote_list", params, asked);
}

/// The page or host tab the view shows, when it lists records.
pub(super) fn visible(app: &App) -> Option<Scope> {
    if app.overlay != Overlay::ConnectionsView && !app.cx_is_under() {
        return None;
    }
    let scope = match app.cx.view.page.clone() {
        page @ (Page::Forwards | Page::Agents | Page::Activity) => Scope::Page(page),
        Page::Keys | Page::Kubernetes => return None,
        _ => {
            let (host, tab) = super::super::panel::shown_tab(app)?;
            tab_scope(&host, tab)?
        }
    };
    Some(scope)
}

/// Asks for what `scope` lists and does not have.
pub(super) fn wanted(app: &mut App, scope: &Scope) {
    if scope.section().is_none() {
        return;
    }
    read_records(app);
    if scope.section() == Some(Tab::Activity) {
        read_activity(app, scope.host());
    }
}

impl App {
    /// Before a frame is drawn: asks for what the Connections view shows and has not read.
    pub(in crate::app) fn cx_reads(&mut self) {
        if let Some(scope) = visible(self) {
            wanted(self, &scope);
        }
        kube_page::refresh(self);
    }
}

fn redrawn(app: &mut App) {
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
}

fn took_activity(app: &mut App, n: Option<u64>, reply: &Value) {
    {
        let mut state = app.cx.pages.0.borrow_mut();
        let Some((_, caller, host)) = state.activity_out.take_if(|(out, ..)| Some(*out) == n)
        else {
            return;
        };
        let (reply, problem) = match result(reply) {
            Ok(reply) => (reply, None),
            Err(e) => {
                state.retry = Some(Instant::now() + super::super::READ_RETRY);
                let before = state
                    .activity
                    .as_ref()
                    .filter(|k| k.caller == caller && k.host == host)
                    .map_or(Value::Null, |k| k.reply.clone());
                let why = super::super::unread("the record of remote activity", &e);
                (before, Some(why))
            }
        };
        state.activity = Some(Rc::new(Activity {
            caller,
            host,
            reply,
            problem,
        }));
    }
    redrawn(app);
}

/// Takes an answer of the pages' own reads. False for anything else.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    let asked = super::super::requests::asked(value);
    if asked["owner"] != "pages" {
        return false;
    }
    let n = asked["n"].as_u64();
    if name == "activity.remote_list" {
        took_activity(app, n, value);
        return true;
    }
    let round = {
        let mut state = app.cx.pages.0.borrow_mut();
        let Some(round) = state.round.as_mut().filter(|r| Some(r.n) == n) else {
            return true;
        };
        round.parts.push(Part {
            name: name.to_owned(),
            host: asked["host"].as_str().map(str::to_owned),
            reply: super::super::requests::body(value).clone(),
        });
        round.out -= 1;
        if round.out > 0 {
            return true;
        }
        state.round.take()
    };
    if let Some(round) = round {
        finish(app, round);
    }
    true
}

/// Everything asked has answered: asks host by host if this service needs it, else keeps what
/// was read.
fn finish(app: &mut App, mut round: Round) {
    let refused = |part: &Part| {
        part.host.is_none()
            && part.name.starts_with("forward.")
            && matches!(
                part.reply["error"]["code"].as_str(),
                Some("invalid_params" | "too_large")
            )
    };
    if round.parts.iter().any(refused) {
        app.cx.pages.0.borrow_mut().per_host = true;
        round.parts.retain(|p| !p.name.starts_with("forward."));
    }
    let bulk = round.parts.iter().any(|p| p.name.starts_with("forward."));
    if !bulk && !round.per_host {
        round.per_host = true;
        let list = round.parts.iter().find(|p| p.name == "host.list");
        round.todo = list.map_or_else(Vec::new, |p| forwarding(&p.reply));
    }
    if !round.todo.is_empty() {
        let next = round.todo.len().min(AT_ONCE);
        let hosts: Vec<String> = round.todo.drain(..next).collect();
        round.out = hosts.len() * 2;
        let n = round.n;
        app.cx.pages.0.borrow_mut().round = Some(round);
        for host in hosts {
            ask(app, "forward.rule_list", json!({"host_id": host}), n);
            ask(app, "forward.list", json!({"host_id": host}), n);
        }
        return;
    }
    let data = assemble(kept(app).as_deref(), |name, params| {
        let host = params["host_id"].as_str();
        let part = |of: Option<&str>| {
            round
                .parts
                .iter()
                .find(|p| p.name == name && p.host.as_deref() == of)
        };
        if let Some(part) = part(host) {
            return result(&part.reply);
        }
        // The one answer for every host: this host's rows of it.
        let all = part(None).map_or(Ok(Value::Null), |p| result(&p.reply))?;
        let rows = all.as_array().into_iter().flatten();
        Ok(rows
            .filter(|row| row["host_id"].as_str() == host)
            .cloned()
            .collect())
    });
    keep(app, data);
    redrawn(app);
}

/// The keys as `sshkey.list` answered, with or without the hosts that use them.
pub(in crate::app::cx) fn keys_answered(app: &mut App, value: &Value) {
    let before = lit_key_command(app);
    let reply = match value.get("error") {
        Some(error) => Err(keys::list_failed(error)),
        None => Ok(keys::parse_list(value)),
    };
    let mut state = app.cx.pages.0.borrow_mut();
    state.keys_asking = false;
    state.keys = Some(reply);
    drop(state);
    let after = lit_key_command(app);
    app.cx.pages.0.borrow().keys_moved.by_itself(before, after);
    app.force_dirty = true;
}

pub(in crate::app::cx) fn reset_keys(app: &mut App) {
    let mut state = app.cx.pages.0.borrow_mut();
    state.keys = None;
    state.keys_asking = false;
    state.keys_moved.by_person();
}

/// A person asked which hosts use each key: the whole list, which runs `ssh -G` per saved host.
pub(super) fn ask_usage(app: &mut App) {
    app.cx.pages.0.borrow_mut().keys_asking = true;
    let asked = super::super::view::keys_request(app);
    launch_asked(app, "sshkey.list", json!({}), asked);
}
