//! Scope pills through the window: when a word becomes a pill, what the keys do while one is in,
//! what each row runs, and the palette's list of those rows. The words and the levels are in
//! `scopes.rs`; the host list is Quick Connect's. Typing, filtering and going a level in or out
//! contact no machine and ask no cluster: only an explicit press on a row does.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::super::scopes::{self, HostNow, Kind, Level};
use super::rows::{Data, FROM_CONFIG, Item, Only, Row, Target, Tile};
use super::{
    App, How, Overlay, call, connect, current_hosts, focus_pane, hosts, items, launch, now,
    read_address, recent_pane, rows, show,
};
use crate::app::connections::Link;
use crate::app::connections_forwards::add_form;
use crate::app::kit;
use crate::app::row_actions::{Menu, Subject};

/// The most characters of a label, pills aside, taken into a search for a command.
const COMMAND_QUERY_MAX: usize = 64;

/// The field the pills sit in: the palette's search, or Quick Connect's.
pub(super) fn field(app: &App) -> &str {
    if app.overlay == Overlay::Palette {
        &app.query
    } else {
        &app.cx.quick.field
    }
}

fn set_field(app: &mut App, text: String) {
    if app.overlay == Overlay::Palette {
        app.query = text;
    } else {
        app.cx.quick.field = text;
    }
}

/// The words that apply now. A read that failed is not kept: the next one asks again.
pub(super) fn words(app: &mut App) -> scopes::Scopes {
    if app.scopes.words.is_none()
        && let Ok(reply) = call(app, "palette.scopes", json!({}))
    {
        app.scopes.words = Some(scopes::Scopes::from_reply(&reply));
    }
    app.scopes.words.clone().unwrap_or_default()
}

/// The scope whose word is all the field holds, while no pill is in.
pub(super) fn offered(app: &App) -> Option<Kind> {
    if app.scopes.pilled() || !app.preedit.is_empty() {
        return None;
    }
    app.scopes.words.as_ref()?.lone(field(app))
}

fn redraw(app: &mut App) {
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
}

/// Reads what the palette's levels list. Local records and files only, and `kubectl config view`;
/// no host or cluster is contacted.
fn load(app: &mut App) {
    if app.overlay != Overlay::Palette || app.scopes.loaded {
        return;
    }
    app.scopes.loaded = true;
    app.cx.quick.picked = None;
    app.cx.quick.read = rows::Read::Nothing;
    app.cx.quick.return_for = None;
    app.cx.quick.error = None;
    load_hosts(app);
    app.cx.quick.awaiting_contexts = true;
    launch(app, "kube.contexts", json!({}));
    if app.cx.quick.data.hosts.is_empty() {
        super::read_config(app);
    }
}

/// A query too long to be run lists only that, and no search for an earlier one replaces it.
fn too_long(app: &mut App) {
    app.palette_seq += 1;
    app.palette_latest
        .store(app.palette_seq, std::sync::atomic::Ordering::Release);
    app.palette_pending = false;
    app.scopes.items.clear();
    app.filtered = vec![json!({"title": super::super::TOO_LONG, "note": true,
        "available": false, "section": "", "chips": []})];
    app.selected = app.filtered.len();
    redraw(app);
}

/// The hosts the palette could not read, read again.
pub(super) fn reload_hosts(app: &mut App) {
    load_hosts(app);
    // Read with the hosts, else on its own here.
    if app.cx.quick.data.typed_unread {
        super::read_typed(app);
    }
    refresh(app);
}

/// The saved hosts and their labels: local records.
fn load_hosts(app: &mut App) {
    if app.scopes.hosts_read {
        return;
    }
    // The remembered entries with them: once for this list, not for each key.
    super::read_typed(app);
    match call(app, "host.list", json!({})) {
        Ok(list) => {
            app.cx.quick.data.hosts_unread = false;
            app.cx.quick.host_failures = 0;
            app.scopes.hosts_read = true;
            app.cx.quick.data.hosts = hosts::hosts_from(&list);
            app.cx.quick.data.unread = None;
        }
        // Read again shortly (`quick::tick`).
        Err(e) => {
            app.cx.quick.data.unread = Some(super::super::unread("your saved hosts", &e));
            app.cx.quick.data.hosts_unread = super::again(app, |state| &mut state.host_failures);
        }
    }
    if let Ok(reply) = call(app, "connections.environments", json!({})) {
        app.cx.quick.data.contexts = rows::context_labels(&reply);
    }
}

/// A search that names saved hosts lists them under `Hosts`: Return follows Quick Connect's rule,
/// `⇥` and the actions key open the host's own list. They lead when what is typed starts a
/// host's name, else they follow the commands.
fn hosts_in_search(app: &mut App, commands: &mut Vec<Value>) {
    app.scopes.items.clear();
    app.scopes.untold = None;
    // As typed: a user is matched exactly.
    let query = crate::app::form::trim_spaces(&app.query).to_owned();
    if query.is_empty() || scopes::is_command_line(&app.query) {
        return;
    }
    load_hosts(app);
    super::read_address(app);
    // Before the rows: an answer that comes at once is in them.
    let first = super::decision(app);
    super::seek(app, &first, true);
    let decision = super::decision(app);
    let all = Data {
        hosts: current_hosts(app),
        ..app.cx.quick.data.clone()
    };
    let mut found = all.hosts.clone();
    if !commands.is_empty() {
        found.retain(|h| hosts::matches(h, &query).is_none_or(|rank| rank < hosts::SCATTERED));
    }
    // A text that reads as an address and is also a name is listed both ways, and Return takes
    // neither.
    let either = rows::also_a_name(&rows::Held::of(&all), &query);
    let data = if either {
        // As the card lists it, so that both are there to press.
        Data {
            hosts: found,
            ..all.clone()
        }
    } else {
        Data {
            hosts: found,
            only: Some(Only::UnderOffer),
            ..Data::default()
        }
    };
    let read = if either {
        app.cx.quick.read.clone()
    } else {
        rows::Read::Nothing
    };
    let mut list = rows::build(&data, &query, &read, &[], now());
    // These rows can be the default, so Return must not open another machine than one typed in
    // full: the decided one leads, and a full address that names none lists no host where
    // nothing else would be ahead of it.
    rows::lead_with(&mut list, &data, &all, &decision, &query);
    let as_typed = decision == rows::Decision::AsTyped(None);
    if as_typed && commands.is_empty() && !either {
        return;
    }
    // The hosts are listed first and none is picked.
    if matches!(decision, rows::Decision::Wait(_) | rows::Decision::Nothing) {
        app.scopes.untold = Some(app.query.clone());
    }
    let leads = match &decision {
        rows::Decision::Search => data
            .hosts
            .iter()
            .any(|h| crate::app::form::fold(&h.label).starts_with(&crate::app::form::fold(&query))),
        _ => !as_typed,
    };
    let at = if leads {
        0
    } else {
        commands
            .iter()
            .position(|r| r["more"] == true)
            .unwrap_or(commands.len())
    };
    let mut shown = values(&list);
    if app.cx.quick.contexts_waited() {
        shown.extend(values(&[Item::Message(rows::READING_CONTEXTS.to_owned())]));
    }
    commands.splice(at..at, shown);
    app.scopes.items = list;
}

// ---------------------------------------------------------------- the list

/// The row that offers to make the lone scope word a pill.
pub(super) fn offer_row(app: &App, kind: Kind) -> Row {
    let palette = app.overlay == Overlay::Palette;
    let (tile, title, under) = match kind {
        Kind::Ssh => {
            // Unread is not none: "0 saved" would say there are no hosts.
            let data = &app.cx.quick.data;
            let saved = match &data.unread {
                Some(why) if data.hosts.is_empty() => why.clone(),
                _ => format!("{} saved", data.hosts.len()),
            };
            let under = if palette {
                saved
            } else {
                "Or keep typing an address".to_owned()
            };
            (Tile::Search, "Search SSH hosts", under)
        }
        Kind::Kubernetes => {
            let under = match app.scopes.contexts.as_ref().map(Vec::len) {
                Some(1) => "1 context".to_owned(),
                Some(n) => format!("{n} contexts"),
                None => "Your contexts".to_owned(),
            };
            (Tile::Search, "Search Kubernetes contexts", under)
        }
        Kind::Forward => (Tile::Search, "Forward a port", "Choose a host".to_owned()),
    };
    let mut row = Row::new(Target::Offer, tile, title.to_owned(), under);
    row.cap = Some("space".to_owned());
    row
}

/// The items of the levels that are not a host list, and `None` for those that are.
pub(super) fn level_items(app: &App, level: &Level) -> Option<Vec<Item>> {
    let query = field(app);
    Some(match level {
        Level::Hosts | Level::ForwardHosts => return None,
        Level::HostActions { host_id, .. } => {
            let menu = app.scopes.menu.as_ref()?;
            let now = host_now(app, host_id);
            scopes::action_items(kit::MAC, menu, &now, app.scopes.expanded, query)
        }
        Level::Contexts => {
            let listed = app.scopes.contexts.as_deref();
            match &app.scopes.contexts_problem {
                Some(why) if listed.is_none() => vec![Item::Message(why.clone())],
                problem => {
                    let mut list =
                        scopes::context_items(listed, &app.cx.quick.data.contexts, query);
                    // Never an empty end where there is more than is listed.
                    let left = app.scopes.contexts_left_out;
                    if left > 0 {
                        let words = format!("{left} more contexts are not listed here");
                        list.push(Item::Message(words));
                    }
                    list.extend(problem.clone().map(Item::Message));
                    list
                }
            }
        }
        Level::Namespaces { context } => {
            let default = app
                .scopes
                .contexts
                .iter()
                .flatten()
                .find(|c| c.name == *context && c.unusable.is_none())
                .map_or("default", |c| c.namespace.as_str());
            let at = now();
            let recent: Vec<(String, String)> = app
                .cx
                .quick
                .data
                .kube
                .iter()
                .filter(|k| k.context == *context)
                .filter_map(|k| Some((k.namespace.clone()?, hosts::ago(k.last_ms, at))))
                .collect();
            scopes::namespace_items(context, default, &recent, query)
        }
        Level::ForwardPort { .. } => {
            let problem = app.scopes.rules_problem.as_deref();
            scopes::forward_items(&app.scopes.rules, problem, query)
        }
    })
}

/// Which hosts list the current level is.
pub(super) fn only(app: &App) -> Option<Only> {
    match app.scopes.pills.level()? {
        Level::Hosts if app.overlay == Overlay::Palette => Some(Only::Palette),
        Level::Hosts => Some(Only::Card),
        Level::ForwardHosts => Some(Only::Forward),
        _ => None,
    }
}

fn host_now(app: &App, id: &str) -> HostNow {
    current_hosts(app).iter().find(|h| h.id == id).map_or(
        HostNow {
            panes: 0,
            forwards_open: 0,
            connected: false,
        },
        |h| HostNow {
            panes: h.panes.len(),
            forwards_open: h.forwards_open,
            connected: h.state == Link::Connected,
        },
    )
}

/// How many things the level holds, for the screen reader.
pub(super) fn count(app: &App) -> usize {
    match app.scopes.pills.level() {
        None => 0,
        Some(Level::Hosts | Level::ForwardHosts) => app.cx.quick.data.hosts.len(),
        Some(Level::HostActions { host_id, .. }) => {
            let now = host_now(app, host_id);
            let goto = usize::from(now.panes > 0);
            let listed = app.scopes.menu.as_ref().map_or(0, |m| {
                m.items
                    .iter()
                    .filter(|i| now.connected || i.action != scopes::DISCONNECT)
                    .count()
            });
            listed + goto
        }
        Some(Level::Contexts) => app.scopes.contexts.as_ref().map_or(0, Vec::len),
        Some(Level::Namespaces { .. }) => items(app)
            .iter()
            .filter(|i| matches!(i, Item::Row(r) if matches!(r.target, Target::Kube { .. })))
            .count(),
        Some(Level::ForwardPort { .. }) => app.scopes.rules.len(),
    }
}

/// The field's spoken name while a pill is in.
pub(super) fn spoken(app: &App) -> Option<String> {
    let pill = app.scopes.pills.0.last()?;
    let data = &app.cx.quick.data;
    if let (Level::Hosts | Level::ForwardHosts, Some(why)) = (&pill.level, &data.unread)
        && data.hosts.is_empty()
    {
        return Some(format!("{}, filter. {why}", pill.title));
    }
    Some(scopes::spoken(pill, count(app)))
}

// ---------------------------------------------------------------- the text changing

/// Core's commands about hosts and keys for a bare word no saved host matches.
fn read_commands(app: &mut App, query: &str) {
    app.scopes.commands.clear();
    app.scopes.command_rows.clear();
    let word = crate::app::form::trim_spaces(query);
    if app.scopes.pills.level() != Some(&Level::Hosts)
        || word.is_empty()
        || word.len() > COMMAND_QUERY_MAX
        || word.contains(['@', '.', ':', ' '])
        || app
            .cx
            .quick
            .data
            .hosts
            .iter()
            .any(|h| hosts::matches(h, word).is_some_and(|rank| rank < hosts::INITIALS))
    {
        return;
    }
    let asked = json!({"query": word, "visibility": ["primary", "advanced", "automation"],
        "catalogued": true, "context": app.palette_scope(), "limit": 30});
    let Ok(reply) = call(app, "actions.search", asked) else {
        return;
    };
    let lowered = crate::app::form::fold(word);
    let mut found = Vec::new();
    for result in reply["results"].as_array().into_iter().flatten() {
        let name = result["name"].as_str().unwrap_or("");
        let shown = &result["presentation"];
        let title = shown["title"].as_str().or(result["title"].as_str());
        let description = shown["description"]
            .as_str()
            .or(result["description"].as_str());
        let (Some(title), Some(description)) = (title, description) else {
            continue;
        };
        // Core's search is loose; a row here names the word or has it as a keyword.
        let named = crate::app::form::fold(title).contains(&lowered)
            || shown["keywords"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|k| k.starts_with(&lowered));
        // Host actions kept out of the palette need a host or have their own page.
        let host = name.starts_with("host.") && shown["visibility"] != "automation";
        if (name.starts_with("sshkey.") || host) && named {
            let command = rows::Command {
                name: name.to_owned(),
                title: title.to_owned(),
                description: description.to_owned(),
            };
            found.push((command, result.clone()));
        }
    }
    // The commands on keys before those that reach a host, each group as Core ranked it.
    found.sort_by_key(|(command, _)| match command.name.as_str() {
        "sshkey.list" => 0,
        name if name.starts_with("sshkey.") => 1,
        _ => 2,
    });
    (app.scopes.commands, app.scopes.command_rows) = found.into_iter().unzip();
}

/// Asks what a changed text needs: how it reads as an address, and matching commands.
pub(super) fn text_changed(app: &mut App) {
    super::context_text_changed(app);
    let query = field(app).to_owned();
    if app.scopes.asked.as_deref() == Some(query.as_str()) {
        return;
    }
    // Set first: without an event loop the answer comes back inside the ask.
    app.scopes.asked = Some(query.clone());
    read_commands(app, &query);
    if matches!(
        app.scopes.pills.level(),
        Some(Level::Hosts | Level::ForwardHosts)
    ) || scopes::is_command_line(&query)
    {
        read_address(app);
    }
    if app.scopes.pills.level() == Some(&Level::Hosts) {
        super::config_for_typing(app);
    }
    super::seek_for_field(app);
}

// ---------------------------------------------------------------- pills

fn entered(app: &mut App) {
    app.cx.quick.picked = None;
    app.cx.quick.held = None;
    app.cx.quick.focus = None;
    app.cx.quick.first = 0;
    app.cx.quick.error = None;
    app.cx.quick.read = rows::Read::Nothing;
    app.scopes.asked = None;
    app.scopes.expanded = false;
    text_changed(app);
    if app.overlay == Overlay::Palette {
        // A search still in flight is for the list this replaces.
        app.palette_seq += 1;
        app.palette_latest
            .store(app.palette_seq, std::sync::atomic::Ordering::Release);
        app.palette_pending = false;
        rebuild(app, false);
    }
    redraw(app);
}

/// Pushes a pill; `rest` is what the field holds under it.
fn push(app: &mut App, title: &str, level: Level, rest: String) {
    load(app);
    let before = if app.scopes.pilled() {
        field(app).to_owned()
    } else {
        String::new()
    };
    if level == Level::Contexts && app.scopes.contexts_problem.take().is_some() {
        app.cx.quick.awaiting_contexts = true;
        launch(app, "kube.contexts", json!({}));
    }
    app.scopes.pills.push(title, level, before);
    set_field(app, rest);
    entered(app);
    if let Some(words) = spoken(app) {
        app.announce(words);
    }
}

fn push_kind(app: &mut App, kind: Kind, rest: String) {
    push(app, kind.title(), kind.level(), rest);
}

/// Back one level, to what the field held there.
pub(super) fn pop(app: &mut App) {
    let Some(pill) = app.scopes.pills.0.pop() else {
        return;
    };
    set_field(app, pill.before);
    if app.scopes.pilled() {
        entered(app);
    } else {
        app.cx.quick.picked = None;
        app.cx.quick.first = 0;
        app.cx.quick.read = rows::Read::Nothing;
        app.scopes.asked = None;
        if app.overlay == Overlay::Palette {
            app.selected = 0;
            app.refilter();
        } else {
            read_address(app);
        }
        redraw(app);
    }
}

/// Space or Tab on a lone scope word.
fn make_pill(app: &mut App) -> bool {
    if app.scopes.pilled() || !app.preedit.is_empty() {
        return false;
    }
    let text = field(app).to_owned();
    let Some(kind) = words(app).lone(&text) else {
        return false;
    };
    push_kind(app, kind, String::new());
    true
}

// ---------------------------------------------------------------- one level in

/// What the host `id` can do, as a level under the hosts.
pub(super) fn open_host_actions(app: &mut App, id: &str, label: &str) {
    let mut context = app.palette_scope();
    context["host_id"] = json!(id);
    let asked = json!({"row": "host", "context": context, "limit": 20});
    let reply = match call(app, "actions.search", asked) {
        Ok(reply) => reply,
        Err(e) => {
            let why = super::super::unread("what this host can do", &e);
            app.failed("Couldn\u{2019}t open the actions", why);
            return;
        }
    };
    let subject = Subject {
        kind: "host".into(),
        id: id.to_owned(),
        label: label.to_owned(),
    };
    let mut menu = Menu::from_reply(subject, &reply);
    if menu.items.is_empty() {
        return;
    }
    if host_now(app, id).panes > 0 {
        for item in &mut menu.items {
            if item.action == "host.remove" {
                item.unavailable = Some(scopes::CLOSE_PANES_FIRST.to_owned());
            }
        }
    }
    // From the list with no pill in, the level is shown in the palette.
    if !app.scopes.pilled() && app.overlay != Overlay::Palette {
        app.cx_close();
        open_palette(app);
    }
    if !app.scopes.pilled() {
        set_field(app, String::new());
        app.scopes
            .pills
            .push(Kind::Ssh.title(), Level::Hosts, String::new());
    }
    app.scopes.menu = Some(menu);
    let level = Level::HostActions {
        host_id: id.to_owned(),
        label: label.to_owned(),
    };
    push(app, label, level, String::new());
}

/// The palette, empty, as its key opens it.
fn open_palette(app: &mut App) {
    app.query.clear();
    app.reset_palette_items();
    app.settle_palette();
    app.set_overlay(Overlay::Palette);
}

fn open_forward(app: &mut App, id: &str) {
    let Some(label) = app
        .cx
        .quick
        .data
        .hosts
        .iter()
        .find(|h| h.id == id)
        .map(|h| h.label.clone())
    else {
        return;
    };
    // Never another host's rules under this one, whether or not the read answers.
    app.scopes.rules.clear();
    app.scopes.rules_problem = None;
    read_rules(app, id);
    let level = Level::ForwardPort {
        host_id: id.to_owned(),
        label: label.clone(),
    };
    push(app, &label, level, String::new());
}

fn read_rules(app: &mut App, host: &str) {
    match call(app, "forward.rule_list", json!({"host_id": host})) {
        Ok(reply) => {
            app.scopes.rules = scopes::rules_from(&reply);
            app.scopes.rules_problem = None;
        }
        Err(e) => {
            let why = super::super::unread("the saved forwards", &e);
            app.scopes.rules_problem = Some(why.clone());
            app.failed("Couldn\u{2019}t list the forwards", why);
        }
    }
}

// ---------------------------------------------------------------- what a row does

/// Leaves the overlay the pills are in.
fn leave(app: &mut App) {
    if app.overlay == Overlay::Palette {
        app.set_overlay(Overlay::None);
    } else {
        app.cx_close();
    }
}

fn run_action(app: &mut App, at: usize) {
    let Some(menu) = app.scopes.menu.clone() else {
        return;
    };
    if menu.item(at).is_none() {
        return;
    }
    if app.overlay == Overlay::Palette {
        app.scopes.clear();
        app.query.clear();
    } else {
        app.cx_close();
        open_palette(app);
    }
    app.run_row_item(&menu, at);
    redraw(app);
}

fn run_command(app: &mut App, name: &str) {
    if name == "sshkey.list" {
        // Listing the keys is what the Keys page does.
        show(app, json!({"view": "manage", "page": "keys"}));
        return;
    }
    let Some(row) = app
        .scopes
        .command_rows
        .iter()
        .find(|r| r["name"] == name)
        .cloned()
    else {
        return;
    };
    let row =
        crate::app::palette_rows::rows_from_search(&row, cfg!(target_os = "macos"), &|_| false)
            .into_iter()
            .next();
    let Some(row) = row else {
        return;
    };
    if app.overlay == Overlay::Palette {
        app.scopes.clear();
        app.query.clear();
    } else {
        app.cx_close();
        open_palette(app);
    }
    app.start_palette_action(name.to_owned(), &row, false);
}

/// Launches `action` for `target`, unless it was asked and is not answered yet.
fn ask_once(app: &mut App, action: &str, target: &str, params: Value) {
    if let Some(asked) = app.cx.once.begin(action, target, Value::Null) {
        super::launch_asked(app, action, params, asked);
    }
}

fn toggle_forward(app: &mut App, rule_id: &str) {
    let Some(Level::ForwardPort { host_id, .. }) = app.scopes.pills.level().cloned() else {
        return;
    };
    let Some(rule) = app.scopes.rules.iter().find(|r| r.id == rule_id).cloned() else {
        return;
    };
    // What was typed for the host is saved before anything connects to it.
    if !rule.open && !crate::app::cx::panel::settle(app, &host_id) {
        return;
    }
    // A rule's id is its host's own: the target names both, as the Forwards page does.
    let target = format!("{host_id} {}", rule.id);
    match (rule.open, rule.forward_id) {
        (true, Some(id)) => ask_once(app, "forward.close", &target, json!({"forward_id": id})),
        (true, None) => {}
        (false, _) => ask_once(
            app,
            "forward.open",
            &target,
            json!({"host_id": host_id, "rule_id": rule.id}),
        ),
    }
    // Without an event loop (captures, tests) the answer is already in.
    if app.proxy.is_none() {
        read_rules(app, &host_id);
        refresh(app);
    }
}

fn new_forward(app: &mut App, there: u16) {
    let Some(Level::ForwardPort { host_id, .. }) = app.scopes.pills.level().cloned() else {
        return;
    };
    let name = app.cx.quick.data.hosts.iter().find(|h| h.id == host_id);
    let name = name.map(|h| h.label.clone()).unwrap_or_default();
    let mut form = crate::app::cx::forward_form::named(add_form(&host_id), &name);
    for field in &mut form.fields {
        match field.key.as_str() {
            "listen_port" => field.text = scopes::local_port(there).to_string(),
            "target_port" => field.text = there.to_string(),
            _ => {}
        }
    }
    leave(app);
    app.form = Some(form);
    app.set_overlay(Overlay::Palette);
}

/// What a Return means here with `how` held: at a host's actions, `⌘⏎` and `⌥⏎` open the host in
/// a new tab or beside the pane, whichever row is lit, as the keys shown there say.
pub(super) fn placed_target(app: &App, target: &Target, how: How) -> Target {
    match app.scopes.pills.level() {
        Some(Level::HostActions { host_id, .. }) if how != How::Return => {
            Target::Host(host_id.clone())
        }
        _ => target.clone(),
    }
}

/// Runs a row that only a pill or the offer of one lists. False for a row that connects, which
/// Quick Connect's own code does.
pub(super) fn activate(app: &mut App, target: &Target) -> bool {
    match target {
        // Nothing connects: the address is the person's to run or change.
        Target::Fill { text, .. } => {
            app.cx.quick.picked = None;
            app.cx.quick.focus = None;
            set_field(app, text.clone());
            if app.overlay == Overlay::Palette {
                app.refilter();
            } else {
                super::changed(app);
            }
            redraw(app);
        }
        Target::Offer => {
            make_pill(app);
        }
        Target::Host(id) if app.scopes.pills.level() == Some(&Level::ForwardHosts) => {
            open_forward(app, id);
        }
        Target::GoPane => {
            let Some(Level::HostActions { host_id, .. }) = app.scopes.pills.level().cloned() else {
                return true;
            };
            let panes: Vec<String> = current_hosts(app)
                .into_iter()
                .find(|h| h.id == host_id)
                .map(|h| h.panes.into_iter().map(|p| p.pane).collect())
                .unwrap_or_default();
            if let Some(pane) = recent_pane(app, &panes) {
                leave(app);
                focus_pane(app, &pane);
            }
        }
        Target::Action(at) => run_action(app, *at),
        Target::More => {
            // The first of the rest takes the place of the row that was pressed.
            let at = rows::rows(&items(app))
                .position(|(_, r)| r.target == Target::More)
                .unwrap_or(0);
            app.scopes.expanded = true;
            app.cx.quick.picked = rows::rows(&items(app))
                .nth(at)
                .map(|(_, r)| r.target.clone());
            if app.overlay == Overlay::Palette {
                rebuild(app, false);
                app.selected = at.min(app.filtered.len().saturating_sub(1));
            }
            redraw(app);
        }
        Target::Context(name) => {
            let level = Level::Namespaces {
                context: name.clone(),
            };
            push(app, name, level, String::new());
        }
        Target::Pods(context) => {
            let params = json!({"view": "manage", "page": "kubernetes", "text": context});
            show(app, params);
        }
        Target::NewForward(there) => new_forward(app, *there),
        Target::Forward(id) => toggle_forward(app, id),
        Target::Command(name) => run_command(app, name),
        Target::SearchAll => {
            let query = field(app).to_owned();
            app.scopes.clear();
            app.query = query;
            app.selected = 0;
            app.refilter();
        }
        _ => return false,
    }
    true
}

/// A press on a row in the palette: what Quick Connect does with it, and the palette closes when
/// that did something.
fn run_in_palette(app: &mut App, target: &Target, how: How) {
    let target = &placed_target(app, target, how);
    // A remembered line that only fills the field, already in it: the card has the row that
    // connects what is typed.
    if let Target::Fill { text, .. } = target
        && *text == app.query
        && !app.scopes.pilled()
    {
        app.cx_ask(json!({"view": "quick", "text": text}));
        return;
    }
    if activate(app, target) {
        return;
    }
    let level = app.scopes.pills.level().cloned();
    app.cx.quick.error = None;
    connect(app, target, how);
    if let Some(error) = app.cx.quick.error.take() {
        app.failed("Couldn\u{2019}t connect", error);
    } else if app.overlay == Overlay::Palette && app.scopes.pills.level() == level.as_ref() {
        app.set_overlay(Overlay::None);
    }
    redraw(app);
}

// ---------------------------------------------------------------- the palette's rows

/// What [`scopes::State::listed`] says while the rows are a pill's: no query equals it.
const PILL_LISTED: &str = "\0";

const READ_AS_CHARS: usize = 56;

fn row_value(at: usize, row: &Row, section: &str) -> Value {
    let mut detail = vec![row.subtitle.clone()];
    detail.extend(row.env.as_ref().map(|e| e.words()));
    detail.extend(row.action.map(str::to_owned));
    detail.extend(row.cap.clone());
    detail.retain(|d| !d.is_empty());
    json!({"pill_row": at, "title": row.title, "description": detail.join(". "),
        "section": section, "available": true, "chips": []})
}

/// The palette's list for `list`: one row value per item that shows.
fn values(list: &[Item]) -> Vec<Value> {
    let mut section = String::new();
    let mut out = Vec::new();
    for (at, item) in list.iter().enumerate() {
        let note = |title: String, section: &str| {
            json!({"pill_row": at, "title": title, "note": true, "available": false,
                "section": section, "chips": []})
        };
        match item {
            Item::Caption(title) => section = title.to_string(),
            Item::ConfigCaption(_) => FROM_CONFIG.clone_into(&mut section),
            Item::Row(row) => out.push(row_value(at, row, &section)),
            Item::Message(text) => out.push(note(text.clone(), &section)),
            // A note is one line: a long reading takes more than one rather than be cut.
            Item::ReadAs(chips) => {
                for line in read_as_lines(chips) {
                    out.push(note(line, &section));
                }
            }
            Item::Reading => out.push(note(rows::READING.to_owned(), &section)),
            Item::Rule | Item::Note | Item::Empty => {}
        }
    }
    out
}

/// The `Read as` chips as lines short enough for the narrowest palette.
fn read_as_lines(chips: &[String]) -> Vec<String> {
    let mut lines = vec!["Read as".to_owned()];
    for chip in chips {
        let last = lines.len() - 1;
        let line = &mut lines[last];
        if line == "Read as" {
            line.push(' ');
        } else if line.chars().count() + chip.chars().count() > READ_AS_CHARS {
            line.push(',');
            lines.push(chip.clone());
            continue;
        } else {
            line.push_str(", ");
        }
        line.push_str(chip);
    }
    lines
}

/// The item of the palette's row `index`.
pub(super) fn row_at(app: &App, index: usize) -> Option<&Row> {
    let at = app.filtered.get(index)?["pill_row"].as_u64()?;
    match app.scopes.items.get(at as usize)? {
        Item::Row(row) => Some(row),
        _ => None,
    }
}

/// Lists the pill's level in the palette. `keep` holds the selection on the same row.
fn rebuild(app: &mut App, keep: bool) {
    // Only a row the person moved to is held: the default is chosen again.
    let selected = (keep && app.scopes.defaulted != Some(app.selected))
        .then(|| row_at(app, app.selected).map(|r| r.target.clone()))
        .flatten();
    let list = items(app);
    let mut filtered = values(&list);
    if let (Some(first), Some(words)) = (filtered.first_mut(), spoken(app)) {
        first["field_label"] = json!(words);
    }
    app.scopes.items = list;
    app.filtered = filtered;
    // The pill's list answers no search: a Return after the pill is gone waits for one.
    app.scopes.listed = PILL_LISTED.to_owned();
    let find = |target: &Target| {
        (0..app.filtered.len()).find(|i| row_at(app, *i).is_some_and(|r| r.target == *target))
    };
    let default = super::default_line(app, &app.scopes.items)
        .and_then(|line| (0..app.filtered.len()).find(|i| app.filtered[*i]["pill_row"] == line));
    // Past the last row nothing is selected, and Return does nothing.
    let none = app.filtered.len();
    app.selected = selected.as_ref().and_then(find).or(default).unwrap_or(none);
    app.scopes.defaulted = Some(default.unwrap_or(none));
}

/// What is listed may have changed: a read answered.
pub(super) fn refresh(app: &mut App) {
    if app.overlay != Overlay::Palette || app.form.is_some() || app.pick.is_some() {
        redraw(app);
        return;
    }
    if app.scopes.pilled() {
        rebuild(app, true);
    } else if offered(app).is_some()
        || scopes::is_command_line(&app.query)
        || app.scopes.untold.as_deref() == Some(app.query.as_str())
    {
        // A Return that waited for the SSH config is this search's now.
        if !super::waiting(app)
            && app
                .scopes
                .waiting
                .as_ref()
                .is_some_and(|(q, _)| *q == app.query)
        {
            app.scopes.held = app.scopes.waiting.take();
        }
        app.refilter();
    }
    redraw(app);
}

/// A ssh command line read back, as the rows that run it.
fn command_rows(app: &App) -> Option<Vec<Item>> {
    let rows::Read::Is(address) = &app.cx.quick.read else {
        return None;
    };
    if !address.command || !scopes::is_command_line(&app.query) {
        return None;
    }
    Some(rows::build(
        &Data::default(),
        &app.query,
        &app.cx.quick.read,
        &[],
        now(),
    ))
}

// ---------------------------------------------------------------- input

fn primary(app: &App) -> bool {
    if cfg!(target_os = "macos") {
        app.modifiers.super_key()
    } else {
        app.modifiers.control_key()
    }
}

fn how(app: &App) -> How {
    if app.modifiers.alt_key() {
        How::SplitRight
    } else if primary(app) {
        How::NewTab
    } else {
        How::Return
    }
}

fn space(key: &WinitKey) -> bool {
    matches!(key, WinitKey::Named(NamedKey::Space))
        || matches!(key, WinitKey::Character(c) if c.as_str() == " ")
}

/// Holds a Return until the text is read; false when it is not waiting for that.
fn held(app: &mut App) -> bool {
    if app.cx.quick.read_due.is_none() && !super::waiting(app) {
        return false;
    }
    let how = how(app);
    super::hold_return(app, how);
    true
}

/// A held Return in the palette: what its selected row does.
pub(super) fn run_selected(app: &mut App, how: How) {
    if let Some(target) = row_at(app, app.selected).map(|r| r.target.clone()) {
        run_in_palette(app, &target, how);
    }
}

/// The saved host of the selected row, for `⇥`, the actions key and `⌘I`.
fn selected_host(row: Option<&Row>) -> Option<(String, String)> {
    let row = row?;
    match &row.target {
        Target::Host(id) => Some((id.clone(), row.title.clone())),
        _ => None,
    }
}

fn host_details(app: &mut App, id: &str) {
    show(
        app,
        json!({"view": "manage", "host_id": id, "tab": "details"}),
    );
}

/// `⌘I`: the selected host's details, also from its list of actions.
fn details(app: &mut App, row: Option<&Row>) {
    if let Some(Level::HostActions { host_id, .. }) = app.scopes.pills.level().cloned() {
        host_details(app, &host_id);
    } else if let Some((id, _)) = selected_host(row) {
        host_details(app, &id);
    }
}

fn is_details_key(app: &App, key: &WinitKey) -> bool {
    primary(app) && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("i"))
}

/// A key in the palette, before the palette's own. False leaves it to them.
fn palette_key(app: &mut App, key: &WinitKey, leader: bool) -> bool {
    if app.pick.is_some() || app.form_prep.is_some() {
        return false;
    }
    if matches!(key, WinitKey::Named(NamedKey::Tab)) {
        app.scopes.held = None;
        app.scopes.waiting = None;
        app.cx.quick.return_for = None;
    }
    if !app.cx.quick.moved.key(key, app.modifiers) {
        return true;
    }
    if !app.scopes.pilled()
        && (space(key) || matches!(key, WinitKey::Named(NamedKey::Tab)))
        && make_pill(app)
    {
        return true;
    }
    let row = row_at(app, app.selected).cloned();
    let enter = matches!(key, WinitKey::Named(NamedKey::Enter));
    if matches!(
        key,
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Escape)
    ) {
        app.scopes.held = None;
        app.scopes.waiting = None;
    }
    // The rows shown answer another query than the one typed: Return waits for its own.
    // (A pasted command line's rows are read at once, so they are never another query's.)
    if enter
        && app.palette_pending
        && app.scopes.listed != app.query
        && !app.scopes.pilled()
        && !scopes::is_command_line(&app.query)
    {
        app.scopes.held = Some((app.query.clone(), app.modifiers));
        return true;
    }
    let tab = matches!(key, WinitKey::Named(NamedKey::Tab));
    if ((tab && !app.modifiers.shift_key()) || app.is_actions_key(key))
        && let Some((id, label)) = selected_host(row.as_ref())
    {
        open_host_actions(app, &id, &label);
        return true;
    }
    if is_details_key(app, key) && row.is_some() {
        details(app, row.as_ref());
        return true;
    }
    // Before the chords are refused: `⌘⏎` and `⌥⏎` belong to these rows.
    if enter && let Some(row) = &row {
        let how = how(app);
        run_in_palette(app, &row.target.clone(), how);
        return true;
    }
    // Nothing is picked until the sources are read: the Return waits for them.
    if enter && !app.scopes.pilled() && super::waiting(app) {
        app.scopes.waiting = Some((app.query.clone(), app.modifiers));
        let text = app.query.clone();
        super::limit_context_wait(app, &text);
        refresh(app);
        return true;
    }
    // The text is still to be read by the busy service: the Return waits for it.
    if enter && (app.scopes.pilled() || scopes::is_command_line(&app.query)) && held(app) {
        return true;
    }
    if !app.scopes.pilled() {
        return false;
    }
    if app.chord_held() {
        if matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("v"))
            && let Some(text) = app.clipboard_text()
        {
            app.push_palette_query(&text);
            app.refilter();
        }
        return true;
    }
    if matches!(
        key,
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Escape)
    ) {
        app.cx.quick.return_for = None;
    }
    match key {
        WinitKey::Named(NamedKey::Escape) => pop(app),
        WinitKey::Named(NamedKey::ArrowDown) if app.selected >= app.filtered.len() => {
            app.selected = crate::app::palette_rows::first_selectable(&app.filtered);
        }
        WinitKey::Named(NamedKey::ArrowDown) => {
            app.selected = crate::app::palette_rows::step_selection(&app.filtered, app.selected, 1);
        }
        WinitKey::Named(NamedKey::ArrowUp) => {
            app.selected =
                crate::app::palette_rows::step_selection(&app.filtered, app.selected, -1);
        }
        WinitKey::Named(NamedKey::Backspace) => {
            if app.query.pop().is_some() {
                app.refilter();
            } else {
                pop(app);
            }
        }
        WinitKey::Named(NamedKey::Space) => {
            app.push_palette_query(" ");
            app.refilter();
        }
        WinitKey::Character(t) if !leader => {
            app.push_palette_query(t);
            app.refilter();
        }
        _ => {}
    }
    true
}

/// A key in Quick Connect, before its own. False leaves it to them.
pub(super) fn card_key(app: &mut App, key: &WinitKey, row: Option<Row>) -> bool {
    if !app.scopes.pilled()
        && (space(key) || matches!(key, WinitKey::Named(NamedKey::Tab)))
        && make_pill(app)
    {
        return true;
    }
    if app.is_actions_key(key)
        && let Some((id, label)) = selected_host(row.as_ref())
    {
        open_host_actions(app, &id, &label);
        return true;
    }
    if !app.scopes.pilled() {
        return false;
    }
    if is_details_key(app, key) {
        details(app, row.as_ref());
        return true;
    }
    match key {
        WinitKey::Named(NamedKey::Escape) => pop(app),
        WinitKey::Named(NamedKey::Backspace) if app.cx.quick.field.is_empty() => pop(app),
        _ => return false,
    }
    true
}

/// The footer's keys while the offer or a pill shows.
pub(super) fn hints(app: &App, selected: Option<&Target>) -> Option<Vec<(String, &'static str)>> {
    let level = app.scopes.pills.level();
    // A command line that was read back has no footer, as the design draws it.
    let read_back = app.overlay == Overlay::Palette
        && level.is_none()
        && scopes::is_command_line(&app.query)
        && matches!(selected, Some(Target::Connect(_) | Target::SaveAs(_)));
    if level.is_none() && selected != Some(&Target::Offer) && !read_back {
        return None;
    }
    Some(scopes::hints(kit::MAC, level, field(app), selected))
}

/// The row height the card and the palette give an item.
pub(super) fn height(item: &Item) -> f32 {
    match item {
        Item::Row(row) if matches!(row.tile, Tile::Line(_)) => 40.0,
        Item::Row(_) => super::draw::ROW,
        _ => 30.0,
    }
}

impl App {
    /// The palette or Quick Connect opens: no pill, and the words are asked afresh.
    pub(in crate::app) fn scopes_reset(&mut self) {
        self.scopes = Default::default();
    }

    pub(in crate::app) fn scopes_config_reloaded(&mut self) {
        self.scopes.words = None;
    }

    /// Keys of the palette's list, for the offer and the pills.
    pub(in crate::app) fn scopes_palette_key(&mut self, key: &WinitKey, leader: bool) -> bool {
        let taken = palette_key(self, key, leader);
        if taken {
            redraw(self);
        }
        taken
    }

    /// The palette is about to search. True when a pill holds the list, which needs no search.
    pub(in crate::app) fn scopes_search(&mut self) -> bool {
        super::context_text_changed(self);
        // An edit takes back a Return that was waiting.
        if self
            .scopes
            .held
            .as_ref()
            .is_some_and(|(q, _)| *q != self.query)
        {
            self.scopes.held = None;
        }
        if self
            .scopes
            .waiting
            .as_ref()
            .is_some_and(|(q, _)| *q != self.query)
        {
            self.scopes.waiting = None;
        }
        if super::super::over(&self.query) {
            too_long(self);
            return true;
        }
        if self.overlay != Overlay::Palette || self.pending_action.is_some() {
            return false;
        }
        if self.scopes.pilled() {
            text_changed(self);
            rebuild(self, false);
            redraw(self);
            return true;
        }
        let query = self.query.clone();
        if words(self).lone(&query).is_some() {
            load(self);
        } else if scopes::is_command_line(&self.query) {
            load(self);
            text_changed(self);
            // What would run shows at once: a Return that follows the text in the same moment
            // must not act on a row of the search before it.
            let mut rows = Vec::new();
            self.scopes_decorate(&mut rows);
            self.selected = crate::app::palette_rows::first_selectable(&rows);
            self.filtered = rows;
        }
        false
    }

    /// The palette's search answered: the offer goes first, the hosts it matches under it, and a
    /// pasted command line is shown as what would run.
    pub(in crate::app) fn scopes_decorate(&mut self, rows: &mut Vec<Value>) {
        if self.overlay != Overlay::Palette || self.pending_action.is_some() {
            return;
        }
        if let Some(list) = command_rows(self) {
            *rows = values(&list);
            self.scopes.items = list;
            return;
        }
        let Some(kind) = offered(self) else {
            hosts_in_search(self, rows);
            return;
        };
        load(self);
        let mut list = vec![Item::Row(Box::new(offer_row(self, kind)))];
        if kind == Kind::Ssh {
            let data = Data {
                hosts: current_hosts(self),
                only: Some(Only::UnderOffer),
                ..Data::default()
            };
            list.extend(rows::build(
                &data,
                &self.query,
                &rows::Read::Nothing,
                &[],
                now(),
            ));
        }
        let mut all = values(&list);
        all.append(rows);
        *rows = all;
        self.scopes.items = list;
    }

    /// The search answered `self.query`: a Return that waited for it runs what it selected.
    pub(in crate::app) fn scopes_listed(&mut self) {
        self.scopes.listed.clone_from(&self.query);
        let Some((query, held)) = self.scopes.held.take() else {
            return;
        };
        if query == self.query && self.overlay == Overlay::Palette {
            let now = std::mem::replace(&mut self.modifiers, held);
            self.run_palette_entry(self.selected);
            self.modifiers = now;
        }
    }

    /// A click or Return on row `index` of the palette. False when it is one of the palette's.
    pub(in crate::app) fn scopes_run_row(&mut self, index: usize) -> bool {
        let Some(target) = row_at(self, index).map(|r| r.target.clone()) else {
            return false;
        };
        let how = how(self);
        run_in_palette(self, &target, how);
        true
    }

    /// Whether a palette query of this text can be run as typed, so it must never be cut.
    pub(in crate::app) fn scopes_runs(&self, query: &str) -> bool {
        self.scopes.pilled() || query.split_whitespace().next() == Some("ssh")
    }

    /// The pills to draw in the palette's header and the field's placeholder under them.
    pub(in crate::app) fn scopes_header(&self) -> Option<(Vec<String>, &'static str)> {
        let level = self.scopes.pills.level()?;
        Some((self.scopes.pills.tokens(), scopes::placeholder(level)))
    }

    /// The footer's keys for the palette while the offer or a pill shows.
    pub(in crate::app) fn scopes_hints(
        &self,
        selected: Option<&Target>,
    ) -> Option<Vec<(String, &'static str)>> {
        hints(self, selected)
    }

    /// A slow read answered.
    pub(in crate::app) fn scopes_answered(&mut self, name: &str, value: &Value) {
        if name == "kube.contexts" {
            match value["error"]["message"].as_str() {
                None => {
                    self.scopes.contexts = Some(scopes::contexts_from(value));
                    self.scopes.contexts_left_out = scopes::contexts_left_out(value);
                    self.scopes.contexts_problem = None;
                }
                // What was listed stays; entering the level again reads them again.
                Some(why) => {
                    self.scopes.contexts_problem = Some(format!(
                        "Could not read your contexts: {}",
                        super::super::panels::plain(why, 200)
                    ));
                }
            }
        }
        if name.starts_with("forward.")
            && let Some(Level::ForwardPort { host_id, .. }) = self.scopes.pills.level().cloned()
        {
            read_rules(self, &host_id);
        }
        if matches!(
            name,
            "host.import_ssh_config" | "host.read_address" | "kube.contexts"
        ) || name.starts_with("forward.")
        {
            refresh(self);
        }
    }
}
