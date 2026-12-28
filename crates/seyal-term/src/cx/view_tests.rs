//! The Connections view against a stand-in for Core: what each call would answer is given, and
//! every call asked is recorded, so no test opens ssh.

use std::collections::HashMap;

use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::list::{Cursor, Line};
use super::*;
use crate::app::cx::{Show, View};
use crate::app::ui_tests::app_with_real_tabs;

#[path = "view_context_tests.rs"]
mod context_requests;
#[path = "view_key_tests.rs"]
mod key_requests;

/// Stands in for Core: canned answers, and the list of what was asked.
#[derive(Default)]
pub(in crate::app::cx) struct Stub {
    pub(in crate::app::cx) replies: HashMap<String, CallResult>,
    /// Actions asked that answer at once.
    pub(in crate::app::cx) sent: Vec<(String, Value)>,
    /// Slow reads asked of the window's worker; their replies are injected by a test.
    pub(in crate::app::cx) launched: Vec<(String, Value)>,
    pub(in crate::app::cx) context_requests: Vec<Value>,
    pub(in crate::app::cx) key_requests: Vec<Value>,
    pub(in crate::app::cx) key_launch_fails: bool,
}

impl Stub {
    pub(super) fn call(&mut self, name: &str, params: Value) -> CallResult {
        // A setting is answered by its key.
        let asked = match params["key"].as_str() {
            Some(key) => format!("{name} {key}"),
            None => name.to_owned(),
        };
        self.sent.push((name.to_owned(), params));
        self.replies.get(&asked).cloned().unwrap_or(Ok(Value::Null))
    }

    pub(in crate::app::cx) fn with(mut self, name: &str, reply: Value) -> Self {
        self.replies.insert(name.to_owned(), Ok(reply));
        self
    }
}

fn prod() -> Value {
    json!({"name": "prod", "display": "prod", "color": "#C8463D", "protected": true})
}

pub(in crate::app::cx) fn host(id: &str, label: &str, group: Option<&str>, extra: Value) -> Value {
    let mut host = json!({"host_id": id, "label": label, "host": format!("{label}.example"),
        "user": "ops", "state": "disconnected", "forwards_open": 0, "favorite": false,
        "group": group, "tags": [], "environment": null, "environment_label": null});
    for (key, value) in extra.as_object().into_iter().flatten() {
        host[key] = value.clone();
    }
    host
}

/// Five hosts in three groups and one without a group; Production is protected by its label.
fn fleet() -> Vec<Value> {
    let protected = || json!({"environment_label": prod()});
    vec![
        host("h1", "orders-db", Some("Production"), protected()),
        host("h2", "orders-api", Some("Production"), protected()),
        host(
            "h3",
            "staging-web",
            Some("Staging"),
            json!({"tags": ["web"], "environment_label":
                {"name": "staging", "display": "staging", "protected": false}}),
        ),
        host("h4", "build-1", Some("Build"), json!({})),
        host("h5", "bastion", None, json!({"favorite": true})),
    ]
}

fn labels() -> Value {
    json!({"protection": true, "labels": [
        {"name": "prod", "display": "prod", "protected": true, "groups": ["Production"]},
        {"name": "staging", "display": "staging", "protected": false, "groups": []},
    ]})
}

pub(in crate::app::cx) fn stub_with(hosts: Vec<Value>) -> Stub {
    Stub::default()
        .with("host.list", Value::Array(hosts))
        .with("connections.environments", labels())
        .with("host.typed_list", json!({"hosts": []}))
        .with("token.list", json!([]))
}

fn stub() -> Stub {
    stub_with(fleet())
}

/// What the panel's tests share with these.
pub(in crate::app::cx) fn fleet_hosts() -> Vec<Value> {
    fleet()
}

pub(in crate::app::cx) fn select_host(app: &mut App, id: &str) {
    click_on(
        app,
        &Hit::Row(Cursor::Host(id.to_owned())),
        ModifiersState::empty(),
    );
}

pub(in crate::app::cx) fn manage() -> Show {
    Show {
        view: View::Manage,
        host_id: None,
        page: None,
        tab: None,
        group: None,
        new_host: false,
        refused: None,
        text: None,
    }
}

pub(in crate::app::cx) fn app_at(width: u32, stub: Stub, show: Show) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (width, 846);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.animations = false;
    app.window_focused = true;
    app.cx.view.stub = Some(stub);
    app.cx_show(show);
    app
}

pub(in crate::app::cx) fn opened_with(stub: Stub) -> App {
    app_at(1488, stub, manage())
}

pub(in crate::app::cx) fn press_key(
    app: &mut App,
    mods: ModifiersState,
    key: WinitKey,
    text: Option<&str>,
) {
    app.modifiers = mods;
    app.cx_key(&key, text);
    app.modifiers = ModifiersState::empty();
}

pub(in crate::app::cx) fn named(app: &mut App, key: NamedKey) {
    press_key(app, ModifiersState::empty(), WinitKey::Named(key), None);
}

pub(in crate::app::cx) fn primary_mod() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

/// A click at the middle of the first thing that means `wanted`.
pub(in crate::app::cx) fn click_on(app: &mut App, wanted: &Hit, mods: ModifiersState) {
    let frame = super::frame(app);
    let mut all = rail::hits(app, &frame);
    all.extend(list::hits(app, &frame));
    let [x, y, w, h] = all
        .iter()
        .find(|(_, hit)| hit == wanted)
        .unwrap_or_else(|| panic!("nothing means {wanted:?} in {all:?}"))
        .0;
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
    app.modifiers = mods;
    super::click(app);
    app.modifiers = ModifiersState::empty();
}

pub(in crate::app::cx) fn sent(app: &App) -> &[(String, Value)] {
    &app.cx.view.stub.as_ref().expect("stub").sent
}

pub(in crate::app::cx) fn launched(app: &App) -> &[(String, Value)] {
    &app.cx.view.stub.as_ref().expect("stub").launched
}

pub(in crate::app::cx) fn sent_named<'a>(app: &'a App, name: &str) -> Vec<&'a Value> {
    sent(app)
        .iter()
        .filter(|(n, _)| n == name)
        .map(|(_, p)| p)
        .collect()
}

/// The calls that would open, change or close something.
const ACTS: [&str; 9] = [
    "remote.open_session",
    "remote.open_typed",
    "remote.reopen_session",
    "kube.open_pane",
    "host.connect",
    "host.disconnect",
    "host.edit",
    "host.rename_group",
    "forward.open",
];

fn acted(app: &App) -> Vec<String> {
    sent(app)
        .iter()
        .chain(launched(app))
        .map(|(n, _)| n.clone())
        .filter(|n| ACTS.contains(&n.as_str()))
        .collect()
}

fn headers(app: &App) -> Vec<(String, usize, bool, bool)> {
    list::lines(app)
        .into_iter()
        .filter_map(|line| match line {
            Line::Header {
                name,
                count,
                protected,
                open,
                ..
            } => Some((name, count, protected.is_some(), open)),
            _ => None,
        })
        .collect()
}

fn counts(app: &App) -> Vec<(String, Option<usize>)> {
    rail::entries(app)
        .into_iter()
        .filter_map(|e| match e {
            rail::Entry::Section { title, count, .. } => Some((title, count)),
            _ => None,
        })
        .collect()
}

fn count_of(app: &App, title: &str) -> Option<usize> {
    counts(app)
        .into_iter()
        .find(|(t, _)| t == title)
        .unwrap_or_else(|| panic!("no rail section {title}"))
        .1
}

pub(in crate::app::cx) fn spoken_rows(app: &App) -> Vec<String> {
    app.cx_accessible()
        .rows
        .into_iter()
        .map(|(_, text, _)| text)
        .collect()
}

/// Selects `ids` together, as command-clicks do.
fn select(app: &mut App, ids: &[&str]) {
    app.cx.view.cursor = Some(Cursor::Host(ids[0].to_owned()));
    for id in &ids[1..] {
        click_on(
            app,
            &Hit::Row(Cursor::Host((*id).to_owned())),
            primary_mod(),
        );
    }
    assert_eq!(app.cx.view.marked, ids);
}

/// Answers the form that is up after `fill` sets its one field.
fn submit(app: &mut App, fill: impl FnOnce(&mut crate::app::form::Field)) {
    assert!(app.overlay == Overlay::Palette, "a form is up");
    assert!(app.cx_is_under(), "the view stays under it");
    let mut form = app.form.clone().expect("form");
    fill(&mut form.fields[0]);
    app.run_form(form);
}

fn pick(value: &'static str) -> impl Fn(&mut crate::app::form::Field) {
    move |field| {
        let at = field.options().iter().position(|c| c.value == value);
        field.index = at.expect("choice");
        field.unset = false;
    }
}

#[test]
fn the_view_covers_the_panes_and_done_or_esc_brings_them_back() {
    let mut app = opened_with(stub());
    assert!(app.overlay == Overlay::ConnectionsView && app.cx_open());
    let frame = super::frame(&app);
    let [_, _, width, height] = app.geometry().viewport;
    assert_eq!(frame.view, view_rect(&app, width, height));
    assert_eq!(frame.mode, Width::Full);
    assert_eq!(frame.rail.expect("rail")[2], 182.0);
    assert_eq!(frame.panel.expect("panel")[2], 404.0);
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None, "Esc closes");
    app.cx_show(manage());
    click_on(&mut app, &Hit::Done, ModifiersState::empty());
    assert!(app.overlay == Overlay::None, "Done closes");
}

#[test]
fn rail_counts_come_from_core_and_unknown_is_blank() {
    let mut app = opened_with(stub());
    assert_eq!(count_of(&app, "All Hosts"), Some(5));
    assert_eq!(count_of(&app, "Favorites"), Some(1));
    assert_eq!(count_of(&app, "Open Now"), Some(0), "known, so 0 shows");
    assert_eq!(count_of(&app, "Forwards"), Some(0));
    assert_eq!(count_of(&app, "Agent Access"), Some(0));
    assert_eq!(count_of(&app, "Kubernetes"), None, "not answered yet");
    assert_eq!(count_of(&app, "SSH Keys"), None);
    assert_eq!(count_of(&app, "Activity"), None);
    // The keys are read when their page asks.
    set_page(&mut app, Page::Keys);
    assert!(app.cx_answered("kube.contexts", &json!({"contexts": [{}, {}, {}]})));
    assert!(app.cx_answered(
        "sshkey.list",
        &json!({"error": {"code": "io", "message": "x"}})
    ));
    assert_eq!(count_of(&app, "Kubernetes"), Some(3));
    assert_eq!(count_of(&app, "SSH Keys"), None, "a failure is not 0");
    let grants = json!([
        {"token_id": "t1", "active": true, "revoked": false, "hosts": ["h1"]},
        {"token_id": "t2", "active": true, "revoked": true, "hosts": ["h1"]},
        {"token_id": "t3", "active": true, "revoked": false, "hosts": []},
    ]);
    let app = opened_with(stub().with("token.list", grants));
    assert_eq!(count_of(&app, "Agent Access"), Some(1));
    let app = opened_with(Stub::default());
    assert_eq!(count_of(&app, "All Hosts"), None, "no answer, no 0");
}

#[test]
fn hosts_are_grouped_a_to_z_with_no_group_last() {
    let app = opened_with(stub());
    let names: Vec<String> = headers(&app).into_iter().map(|h| h.0).collect();
    assert_eq!(names, ["Build", "Production", "Staging", "No group"]);
    assert_eq!(list::hosts_shown(&app), ["h4", "h1", "h2", "h3", "h5"]);
}

#[test]
fn a_protected_group_shows_a_lock() {
    let app = opened_with(stub());
    let locked: Vec<String> = headers(&app)
        .into_iter()
        .filter(|h| h.2)
        .map(|h| h.0)
        .collect();
    assert_eq!(locked, ["Production"]);
    // Labels on the hosts alone protect a group only when all of them are protected.
    let own = vec![
        host("h1", "a", Some("Lab"), json!({"environment_label": prod()})),
        host("h2", "b", Some("Lab"), json!({})),
        host(
            "h3",
            "c",
            Some("Core"),
            json!({"environment_label": prod()}),
        ),
    ];
    let app = opened_with(stub_with(own));
    let locked: Vec<bool> = headers(&app).into_iter().map(|h| h.2).collect();
    assert_eq!(locked, [true, false]);
}

#[test]
fn collapsing_a_group_hides_its_rows_and_survives_a_refresh() {
    let mut app = opened_with(stub());
    click_on(
        &mut app,
        &Hit::Header("production".into()),
        ModifiersState::empty(),
    );
    assert_eq!(list::hosts_shown(&app), ["h4", "h3", "h5"]);
    app.cx_event(&json!({"kind": "host.edited", "data": {"host_id": "h1"}}));
    assert_eq!(list::hosts_shown(&app), ["h4", "h3", "h5"]);
    named(&mut app, NamedKey::ArrowRight);
    assert_eq!(list::hosts_shown(&app).len(), 5, "Right expands");
    named(&mut app, NamedKey::ArrowLeft);
    assert_eq!(list::hosts_shown(&app).len(), 3, "Left collapses");
}

#[test]
fn search_filters_groups_tags_and_labels() {
    for (query, want) in [
        ("produc", vec!["h1", "h2"]),
        ("web", vec!["h3"]),
        ("prod", vec!["h1", "h2"]),
        ("bast", vec!["h5"]),
    ] {
        let mut app = opened_with(stub());
        app.cx_text(query);
        assert_eq!(list::hosts_shown(&app), want, "{query}");
    }
    let mut app = opened_with(stub());
    app.cx_text("zzz");
    assert!(headers(&app).is_empty(), "a group with no match goes");
    let spoken = spoken_rows(&app);
    assert!(spoken.contains(&"No host matches \u{201c}zzz\u{201d}.".to_owned()));
    assert!(spoken.contains(&"New Host\u{2026}".to_owned()));
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::ConnectionsView, "Esc clears first");
    assert_eq!(list::hosts_shown(&app).len(), 5);
}

#[test]
fn tab_cycles_rail_list_panel() {
    let mut app = opened_with(stub());
    assert_eq!(app.cx.view.focus, Column::List);
    // Inside the panel Tab goes control by control (`panel_tests.rs`): a column is noted once.
    let mut seen = Vec::new();
    for _ in 0..40 {
        named(&mut app, NamedKey::Tab);
        if seen.last() != Some(&app.cx.view.focus) {
            seen.push(app.cx.view.focus);
        }
        if app.cx.view.focus == Column::List {
            break;
        }
    }
    assert_eq!(
        seen,
        [
            Column::Panel,
            Column::Header(0),
            Column::Header(1),
            Column::Header(2),
            // The rail's `+` has a stop of its own.
            Column::Add,
            Column::Rail,
            Column::List
        ]
    );
    press_key(
        &mut app,
        ModifiersState::SHIFT,
        WinitKey::Named(NamedKey::Tab),
        None,
    );
    assert_eq!(app.cx.view.focus, Column::Rail);
    named(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.cx.view.page, Page::Favorites, "arrows move in the rail");
}

#[test]
fn shift_arrows_select_several_and_show_the_bar() {
    let mut app = opened_with(stub());
    for _ in 0..2 {
        press_key(
            &mut app,
            ModifiersState::SHIFT,
            WinitKey::Named(NamedKey::ArrowDown),
            None,
        );
    }
    assert_eq!(app.cx.view.marked, ["h4", "h1", "h2"]);
    assert!(list::layout(&app, &super::frame(&app)).bar.is_some());
    assert!(!panel_shown(&app), "the bar replaces the panel");
    let spoken = spoken_rows(&app);
    for want in ["3 selected", "Group\u{2026}", "Label\u{2026}"] {
        assert!(spoken.contains(&want.to_owned()), "{want}");
    }
    named(&mut app, NamedKey::Escape);
    assert!(app.cx.view.marked.is_empty() && app.overlay == Overlay::ConnectionsView);
    click_on(
        &mut app,
        &Hit::Row(Cursor::Host("h5".into())),
        ModifiersState::SHIFT,
    );
    assert_eq!(app.cx.view.marked, ["h2", "h3", "h5"], "Shift-click");
}

#[test]
fn group_for_three_hosts_edits_each() {
    let mut app = opened_with(stub());
    select(&mut app, &["h3", "h4", "h5"]);
    click_on(&mut app, &Hit::BarGroup, ModifiersState::empty());
    submit(&mut app, |field| field.text = "Lab".into());
    assert_eq!(
        sent_named(&app, "host.edit"),
        [
            &json!({"host_id": "h3", "group": "Lab"}),
            &json!({"host_id": "h4", "group": "Lab"}),
            &json!({"host_id": "h5", "group": "Lab"}),
        ]
    );
    assert!(app.overlay == Overlay::ConnectionsView);
    // Empty clears the group.
    click_on(&mut app, &Hit::BarGroup, ModifiersState::empty());
    submit(&mut app, |_| {});
    assert_eq!(
        sent_named(&app, "host.edit").last(),
        Some(&&json!({"host_id": "h5", "group": null}))
    );
}

#[test]
fn removing_a_protected_label_asks_first_and_cancel_is_default() {
    let mut app = opened_with(stub());
    select(&mut app, &["h1", "h2", "h3"]);
    click_on(&mut app, &Hit::BarLabel, ModifiersState::empty());
    submit(&mut app, pick("staging"));
    let card = app.confirm.clone().expect("asks");
    assert_eq!(card.title, "Remove the prod label from 2 hosts?");
    assert_eq!(card.detail, "They will no longer be protected.");
    assert_eq!(card.label, "Remove Label");
    assert_eq!((card.focus, card.cancel_label()), (0, "Cancel"));
    app.confirm_key(&WinitKey::Named(NamedKey::Enter));
    assert!(
        sent_named(&app, "host.edit").is_empty(),
        "Cancel is default"
    );
    assert!(app.overlay == Overlay::ConnectionsView);
    click_on(&mut app, &Hit::BarLabel, ModifiersState::empty());
    submit(&mut app, pick("staging"));
    app.close_confirm(true);
    assert_eq!(sent_named(&app, "host.edit").len(), 3);
    // The group's own label keeps them protected: nothing to ask.
    click_on(&mut app, &Hit::BarLabel, ModifiersState::empty());
    submit(&mut app, pick(""));
    assert!(app.confirm.is_none());
    assert_eq!(
        sent_named(&app, "host.edit").last(),
        Some(&&json!({"host_id": "h3", "environment": null}))
    );
    // Moving out of the group that carries the label asks too.
    click_on(&mut app, &Hit::BarGroup, ModifiersState::empty());
    submit(&mut app, |field| field.text = "Lab".into());
    assert_eq!(
        app.confirm.as_ref().map(|c| c.title.as_str()),
        Some("Remove the prod label from 2 hosts?")
    );
}

#[test]
fn rename_group_calls_core_and_shows_a_refusal() {
    let mut refusing = stub();
    refusing.replies.insert(
        "host.rename_group".into(),
        Err(ErrorBody::new(
            "protected_target",
            "The prod label covers the group",
        )),
    );
    let mut app = opened_with(refusing);
    let kind = MenuKind::Group("production".into());
    let titles: Vec<String> = menus::items(&app, &kind)
        .into_iter()
        .map(|i| i.title)
        .collect();
    assert_eq!(
        titles,
        ["Rename Group\u{2026}", "Protected by the prod label"]
    );
    menus::open(&mut app, kind, None);
    named(&mut app, NamedKey::Enter);
    submit(&mut app, |field| {
        assert_eq!(field.text, "Production");
        field.text = "Prod".into();
    });
    assert_eq!(
        sent_named(&app, "host.rename_group"),
        [&json!({"from": "Production", "to": "Prod"})]
    );
    assert_eq!(
        app.cx.view.error.as_deref(),
        Some("The prod label covers the group")
    );
    assert!(spoken_rows(&app).contains(&"The prod label covers the group".to_owned()));
}

fn typed_at(last_ms: u64) -> Value {
    json!({"hosts": [{"id": "t1", "display": "deploy@10.0.4.40", "host": "10.0.4.40",
        "key_name": "deploy_ed25519", "last_ms": last_ms}]})
}

fn typed() -> Value {
    typed_at(1)
}

fn recent() -> Show {
    let mut show = manage();
    show.page = Some("recent".into());
    show
}

#[test]
fn the_recent_page_lists_typed_hosts_and_the_switch_sets_the_setting() {
    let stub = stub().with("host.typed_list", typed()).with(
        "settings.get connections.remember_typed",
        json!({"value": false}),
    );
    let mut app = app_at(1488, stub, recent());
    assert_eq!(count_of(&app, "Recent"), Some(1));
    let lines = list::lines(&app);
    assert!(matches!(&lines[..], [Line::Typed(t), Line::Card] if t.id == "t1"));
    let spoken = spoken_rows(&app);
    assert!(spoken.contains(&"Remember hosts I type, switch, off".to_owned()));
    assert!(spoken.contains(&"Save as Host\u{2026}: deploy@10.0.4.40".to_owned()));
    click_on(&mut app, &Hit::Switch, ModifiersState::empty());
    assert_eq!(
        sent_named(&app, "settings.set")[0]["value"],
        json!(true),
        "off turns on without asking"
    );
    assert!(app.confirm.is_none());
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        sent_named(&app, "remote.open_typed")[0]["typed_id"],
        json!("t1")
    );
}

#[test]
fn turning_remembering_off_offers_remove_all_and_keeps_by_default() {
    let mut app = app_at(1488, stub().with("host.typed_list", typed()), recent());
    click_on(&mut app, &Hit::Switch, ModifiersState::empty());
    assert_eq!(sent_named(&app, "settings.set")[0]["value"], json!(false));
    let card = app.confirm.clone().expect("asks");
    assert_eq!(card.title, "Stop remembering hosts you type?");
    assert_eq!(
        card.detail,
        "1 remembered host is kept until you remove it."
    );
    assert_eq!((card.label.as_str(), card.focus), ("Remove All", 0));
    assert_eq!(card.cancel_label(), "Keep Them");
    assert_eq!(card.action, "host.typed_remove");
    assert_eq!(card.accepted_params(), json!({"all": true}));
    app.confirm_key(&WinitKey::Named(NamedKey::Enter));
    assert!(sent_named(&app, "host.typed_remove").is_empty());
    assert!(app.overlay == Overlay::ConnectionsView);
}

#[test]
fn medium_width_puts_the_rail_in_a_menu() {
    let mut app = app_at(1100, stub(), manage());
    let frame = super::frame(&app);
    assert_eq!(frame.mode, Width::Medium);
    assert!(frame.rail.is_none() && frame.panel.is_some());
    assert!(spoken_rows(&app).contains(&"All Hosts, menu button".to_owned()));
    click_on(&mut app, &Hit::PageMenu, ModifiersState::empty());
    let spoken = spoken_rows(&app);
    assert!(spoken.contains(&"All Hosts, 5".to_owned()));
    assert!(spoken.contains(&"Agent Access, 0".to_owned()));
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.cx.view.page, Page::Favorites);
    assert!(spoken_rows(&app).contains(&"Favorites, menu button".to_owned()));
}

#[test]
fn a_medium_window_reserves_the_full_page_menu_height_before_the_page() {
    let mut app = app_at(900, stub(), manage());
    app.viewport_size = (900, 360);
    super::set_page(&mut app, Page::Forwards);
    let frame = super::frame(&app);
    assert_eq!(frame.mode, Width::Medium);
    let [_, top, _, height] = rail::head(&app, &frame).page_menu.expect("page menu");
    assert!(
        frame.page[1] >= top + height,
        "the page starts at {} inside a button that ends at {}",
        frame.page[1],
        top + height
    );
}

#[test]
fn ssh_config_page_titles_and_controls_start_below_the_medium_page_menu() {
    for (width, height) in [(900, 360), (1100, 650)] {
        let mut app = app_at(width, stub(), manage());
        app.viewport_size = (width, height);
        for import in [true, false] {
            let (title, close) = if import {
                cards::import::open_import(&mut app);
                ("Save hosts from your SSH config", cards::Ctl::Cancel)
            } else {
                cards::import::open_export(&mut app, Vec::new());
                ("Export as SSH Config", cards::Ctl::Done)
            };
            let frame = super::frame(&app);
            assert_eq!(frame.mode, Width::Medium);
            let [_, top, _, menu_height] = rail::head(&app, &frame).page_menu.expect("page menu");
            let bottom = top + menu_height;
            let mut scene = crate::app::gpu::UiScene::default();
            super::draw(&app, &mut scene, width as f32, height as f32);
            let texts = scene.texts();
            let heading = texts.iter().find(|text| text.text == title).expect(title);
            assert!(
                heading.rect[1] >= bottom,
                "{title} starts at {} inside a menu button ending at {bottom}",
                heading.rect[1]
            );
            let clip = heading.clip.expect("a clipped page");
            assert!(clip[1] >= bottom && clip[3] > 0.0, "{title}: {clip:?}");
            let close = cards::rect_of(&app, close).expect("closing control");
            assert!(close[1] >= bottom && close[1] + close[3] <= height as f32);
        }
    }
}

#[test]
fn compact_ssh_config_import_rows_and_footer_have_separate_space() {
    for width in [500, 900] {
        let mut app = app_at(width, stub(), manage());
        app.viewport_size = (width, 360);
        cards::import::open_import(&mut app);
        app.cx_answered(
            "host.import_ssh_config",
            &json!({
                "path": "/example/config",
                "dry_run": true,
                "skipped": [{"pattern": "*"}],
                "candidates": [{
                    "alias": "sample-alias",
                    "status": "new",
                    "effective": {"hostname": "example.invalid", "user": "ops", "port": 22}
                }]
            }),
        );
        let mut scene = crate::app::gpu::UiScene::default();
        super::draw(&app, &mut scene, width as f32, 360.0);
        let texts = scene.texts();
        let by_text = |word: &str| {
            texts
                .iter()
                .find(|text| text.text.contains(word))
                .unwrap_or_else(|| panic!("missing {word} at {width}×360"))
                .rect
        };
        let detail = by_text("ops@example.invalid");
        let wildcard = by_text("wildcard entry");
        let heading = by_text("Put them in group");
        let group = cards::rect_of(&app, cards::Ctl::Group).expect("group");
        let row = cards::rect_of(&app, cards::Ctl::Row(0)).expect("visible host row");
        assert!(
            detail[1] + detail[3] <= wildcard[1] || wildcard[1] + wildcard[3] <= detail[1],
            "detail overlaps the summary at {width}×360"
        );
        assert!(
            row[1] + row[3] <= wildcard[1] || wildcard[1] + wildcard[3] <= row[1],
            "row hit overlaps the summary at {width}×360"
        );
        assert!(
            wildcard[1] + wildcard[3] <= heading[1],
            "summary overlaps the group label at {width}×360"
        );
        assert!(
            wildcard[1] + wildcard[3] <= group[1],
            "summary overlaps the group control at {width}×360"
        );
        assert!(
            row[1] + row[3] <= heading[1],
            "row hit overlaps the group label at {width}×360"
        );
    }
}

#[test]
fn narrow_width_shows_one_thing_at_a_time_and_esc_goes_back() {
    let mut app = app_at(700, stub(), manage());
    let frame = super::frame(&app);
    assert_eq!(frame.mode, Width::Narrow);
    assert!(frame.rail.is_none() && frame.panel.is_none());
    assert_eq!(frame.list[2], frame.view[2]);
    click_on(
        &mut app,
        &Hit::Row(Cursor::Host("h1".into())),
        ModifiersState::empty(),
    );
    let frame = super::frame(&app);
    assert_eq!(frame.panel, Some(frame.list), "the panel is over the list");
    assert!(!app.cx_sliding(Instant::now()), "reduced motion: no slide");
    named(&mut app, NamedKey::Escape);
    assert!(super::frame(&app).panel.is_none());
    assert!(app.overlay == Overlay::ConnectionsView);
    click_on(&mut app, &Hit::SearchIcon, ModifiersState::empty());
    assert!(rail::head(&app, &super::frame(&app)).search.is_some());
    named(&mut app, NamedKey::Escape);
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn return_follows_the_quick_connect_rule() {
    let ready = |app: &mut App| {
        app.panels
            .rows
            .append(&mut panels::pane_rows(&json!({"rows": [
            {"pane": "p9", "session": "p9", "title": "t", "tab": "t1",
             "host": "ops@orders-db.example",
             "saved_host": {"id": "h1", "label": "orders-db",
                 "endpoint": "ops@orders-db.example"}}]})));
        app.cx.view.cursor = Some(Cursor::Host("h1".into()));
    };
    let mut app = opened_with(stub());
    ready(&mut app);
    named(&mut app, NamedKey::Enter);
    assert_eq!(sent_named(&app, "pane.focus"), [&json!({"pane": "p9"})]);
    for (mods, placement) in [(primary_mod(), "new_tab"), (ModifiersState::ALT, "split")] {
        let mut app = opened_with(stub());
        ready(&mut app);
        press_key(&mut app, mods, WinitKey::Named(NamedKey::Enter), None);
        let asked = sent_named(&app, "remote.open_session");
        assert_eq!(asked[0]["placement"], json!(placement));
        assert!(app.overlay == Overlay::None);
    }
    let mut app = opened_with(stub());
    app.cx.view.cursor = Some(Cursor::Host("h1".into()));
    named(&mut app, NamedKey::Enter);
    let asked = sent_named(&app, "remote.open_session");
    assert_eq!(asked[0]["host_id"], json!("h1"));
    assert_eq!(asked[0]["placement"], json!("new_tab"));
}

#[test]
fn opening_at_a_host_selects_it_and_its_group_is_expanded() {
    let mut app = opened_with(stub());
    click_on(
        &mut app,
        &Hit::Header("staging".into()),
        ModifiersState::empty(),
    );
    named(&mut app, NamedKey::Escape);
    let mut show = manage();
    show.host_id = Some("h3".into());
    app.cx_show(show);
    assert_eq!(app.cx_selected_host().as_deref(), Some("h3"));
    assert!(list::hosts_shown(&app).contains(&"h3".to_owned()));
    let mut show = manage();
    show.group = Some("Production".into());
    app.cx_show(show);
    assert_eq!(app.cx.view.page, Page::Group("production".into()));
    assert_eq!(list::hosts_shown(&app), ["h1", "h2"]);
}

#[test]
fn hostile_group_and_tag_names_are_cleaned() {
    let evil = vec![host(
        "h1",
        "a\u{202e}b\u{7}",
        Some("Gr\u{1b}[31m\nup\u{2066}"),
        json!({"tags": ["t\u{202e}ag\r\n"]}),
    )];
    let app = opened_with(stub_with(evil));
    let shown: Vec<String> = spoken_rows(&app)
        .into_iter()
        .chain(counts(&app).into_iter().map(|c| c.0))
        .collect();
    let hidden =
        |c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    for text in shown {
        assert!(!text.chars().any(hidden), "{text:?}");
    }
}

#[test]
fn nothing_connects_while_browsing() {
    let mut app = opened_with(stub().with("host.typed_list", typed()));
    for key in [
        NamedKey::ArrowDown,
        NamedKey::ArrowDown,
        NamedKey::ArrowUp,
        NamedKey::Tab,
        NamedKey::Tab,
    ] {
        named(&mut app, key);
    }
    app.cx_text("orders");
    named(&mut app, NamedKey::Escape);
    for hit in [
        Hit::Rail(Page::Recent),
        Hit::Rail(Page::Open),
        Hit::Rail(Page::Keys),
        Hit::Rail(Page::All),
        Hit::Header("build".into()),
        Hit::Row(Cursor::Host("h2".into())),
        Hit::More,
    ] {
        click_on(&mut app, &hit, ModifiersState::empty());
    }
    super::hover(&mut app);
    super::right_click(&mut app);
    assert_eq!(acted(&app), Vec::<String>::new());
}

#[test]
fn rows_and_headers_are_announced() {
    let app = opened_with(stub());
    let spoken = spoken_rows(&app);
    for want in [
        "Connections sections, list",
        "All Hosts, 5",
        "Production, 2, protected",
        "Production, 2 hosts, protected, expanded",
        "orders-db, Production, prod, protected",
        "bastion, favorite",
    ] {
        assert!(spoken.contains(&want.to_owned()), "{want}: {spoken:#?}");
    }
    let empty = opened_with(stub_with(Vec::new()));
    let chord = if cfg!(target_os = "macos") {
        "\u{21e7}\u{2318}K"
    } else {
        "Ctrl+Shift+K"
    };
    assert!(spoken_rows(&empty).contains(&format!(
        "No saved hosts. Type an address in Quick Connect ({chord}) to connect, or add one here."
    )));
}

#[test]
fn export_asks_for_a_new_file_over_the_view() {
    let mut app = opened_with(stub());
    click_on(&mut app, &Hit::More, ModifiersState::empty());
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::Enter);
    // The export is a page; `Save to a File…` on it asks for the path.
    app.cx_answered("host.export_ssh_config", &json!({"text": "Host web\n"}));
    press_key(
        &mut app,
        ModifiersState::SHIFT,
        WinitKey::Named(NamedKey::Tab),
        None,
    );
    named(&mut app, NamedKey::Enter);
    let form = app.form.as_ref().expect("form");
    assert_eq!(form.action, "host.export_ssh_config");
    assert_eq!(form.fields[0].key, "path");
    assert!(
        !form.fields[0].optional,
        "without a file nothing would show"
    );
    assert!(app.cx_is_under(), "the view stays under the form");
    app.set_overlay(Overlay::None);
    assert!(app.overlay == Overlay::ConnectionsView, "and comes back");
}

#[test]
fn recent_is_one_list_newest_first_of_saved_and_typed() {
    let opened = |id: &str, when: u64| {
        let extra = json!({"last_opened_ms": when});
        host(id, id, Some("Lab"), extra)
    };
    let stub =
        stub_with(vec![opened("old", 10), opened("new", 30)]).with("host.typed_list", typed_at(20));
    let app = app_at(1488, stub, recent());
    let order: Vec<String> = list::lines(&app)
        .into_iter()
        .map(|line| match line {
            Line::Host(h) => h.id.clone(),
            Line::Typed(t) => t.id,
            Line::Card => "card".into(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(order, ["new", "t1", "old", "card"]);
}

#[test]
fn a_narrow_window_lists_hosts_without_headers_and_the_menu_picks_a_group() {
    let mut app = app_at(500, stub(), manage());
    assert!(headers(&app).is_empty());
    assert_eq!(list::hosts_shown(&app), ["h4", "h1", "h2", "h3", "h5"]);
    click_on(&mut app, &Hit::PageMenu, ModifiersState::empty());
    let at = menus::items(&app, &MenuKind::Pages)
        .iter()
        .position(|i| i.title == "Production")
        .expect("the group");
    menus::press_item(&mut app, at);
    assert_eq!(list::hosts_shown(&app), ["h1", "h2"]);
}

#[test]
fn a_menu_opened_by_a_press_has_no_row_lit_until_something_moves() {
    let mut app = opened_with(stub());
    let at = |app: &App| app.cx.view.menu.as_ref().expect("menu").at;
    click_on(&mut app, &Hit::More, ModifiersState::empty());
    assert_eq!(at(&app), None);
    named(&mut app, NamedKey::Enter);
    assert!(app.cx.view.menu.is_some(), "Enter has nothing to choose");
    named(&mut app, NamedKey::ArrowUp);
    assert_eq!(at(&app), Some(3));
    named(&mut app, NamedKey::Escape);
    named(&mut app, NamedKey::ArrowUp);
    menus::open(&mut app, MenuKind::More, None);
    assert_eq!(at(&app), Some(0), "opened by keyboard");
}

#[test]
fn a_smaller_window_takes_the_room_from_the_sidebar_while_the_view_is_up() {
    for (width, during) in [(1488, None), (980, Some(false)), (500, Some(true))] {
        let mut app = app_at(width, stub(), manage());
        named(&mut app, NamedKey::Escape);
        let before = app.geometry().left_panel.map(|r| r[2]);
        let kept = app.panels.rail;
        app.pane_sizes.insert("p".into(), (80, 24));
        app.cx_show(manage());
        assert_eq!(app.cx_sidebar_yields(width as f32), during, "{width}");
        let now = app.geometry().left_panel.map(|r| r[2]);
        match during {
            None => assert_eq!(now, before),
            Some(false) => assert!(now < before, "the rail: {now:?} {before:?}"),
            Some(true) => assert_eq!(now, None),
        }
        assert_eq!(app.cx_keeps_size("p"), during.is_some());
        assert_eq!(app.panels.rail, kept, "no setting changes");
        named(&mut app, NamedKey::Escape);
        assert_eq!(app.geometry().left_panel.map(|r| r[2]), before, "{width}");
        assert!(!app.cx_keeps_size("p"));
    }
}

#[test]
fn opening_the_view_checks_the_hosts_that_look_connected() {
    let host = |id: &str, state: &str| json!({"host_id": id, "label": id, "host": format!("{id}.example"), "state": state});
    let app = opened_with(stub_with(vec![
        host("h1", "connected"),
        host("h2", "disconnected"),
    ]));
    let asked: Vec<&Value> = launched(&app)
        .iter()
        .filter(|(name, _)| name == "host.status")
        .map(|(_, params)| params)
        .collect();
    assert_eq!(asked, [&json!({"host_id": "h1"})]);
}

#[test]
fn hosts_the_view_cannot_read_again_stay_listed_with_the_reason() {
    let host = json!({"host_id": "h1", "label": "orders-db", "host": "orders.example"});
    let mut app = opened_with(stub_with(vec![host]));
    let stub = app.cx.view.stub.as_mut().expect("stub");
    let gone = seyal_protocol::ErrorBody::new("unavailable", "gone");
    stub.replies.insert("host.list".into(), Err(gone));
    app.cx_event(&json!({"kind": "host.state", "data": {"host_id": "h1"}}));
    assert_eq!(app.cx.view.data.hosts.len(), 1);
    assert_eq!(
        app.cx.view.data.unread.as_deref(),
        Some("Could not read your saved hosts: gone")
    );
    let stub = app.cx.view.stub.as_mut().expect("stub");
    let back = json!([{"host_id": "h1", "label": "orders-db", "host": "orders.example"}]);
    stub.replies.insert("host.list".into(), Ok(back));
    app.cx_tick(std::time::Instant::now() + std::time::Duration::from_secs(3));
    assert!(app.cx.view.data.unread.is_none());
}

/// Reading the keys runs `ssh -G`, `ssh-keygen` and `ssh-add`, so only what shows them asks.
#[test]
fn opening_the_view_does_not_read_keys_but_entering_the_keys_page_does() {
    let asked = |app: &App| {
        launched(app)
            .iter()
            .filter(|(name, _)| name == "sshkey.list")
            .count()
    };
    let mut app = opened_with(stub());
    assert_eq!(asked(&app), 0);
    assert_eq!(count_of(&app, "SSH Keys"), None);
    set_page(&mut app, Page::Keys);
    assert_eq!(asked(&app), 1);
    assert!(app.cx_answered("sshkey.list", &json!({"keys": [{}, {}]})));
    assert_eq!(count_of(&app, "SSH Keys"), Some(2));
    set_page(&mut app, Page::All);
    set_page(&mut app, Page::Keys);
    assert_eq!(asked(&app), 1, "once known they are not read again");
    let mut show = manage();
    show.page = Some("keys".into());
    let mut app = opened_with(stub());
    app.cx_show(show);
    assert_eq!(asked(&app), 1);
}

/// Return in the search connects to the selected row, so it is the named or best match and not
/// whichever group is drawn first.
#[test]
fn a_search_selects_the_exact_or_best_match_wherever_its_group_sits() {
    let host = |id: &str, label: &str, group: &str| json!({"host_id": id, "label": label, "host": format!("{id}.example"), "group": group});
    let mut app = opened_with(stub_with(vec![
        host("h120", "host-120", "group-0"),
        host("h112", "my-host-7", "group-1"),
        host("h12", "host-12", "group-9"),
        host("h7", "host-77", "group-9"),
    ]));
    let chosen = |app: &App| match list::cursor(app) {
        Some(Cursor::Host(id)) => id,
        other => panic!("{other:?}"),
    };
    let search = |app: &mut App, text: &str| {
        app.cx.view.query = text.to_owned();
        changed(app);
    };
    search(&mut app, "host-12");
    assert_eq!(chosen(&app), "h12", "named exactly");
    assert_eq!(list::hosts_shown(&app)[0], "h120", "the drawn order stands");
    // The name's start beats a word inside an earlier group's name.
    search(&mut app, "host-7");
    assert_eq!(chosen(&app), "h7");
    search(&mut app, "host-1");
    assert_eq!(chosen(&app), "h120", "equals go by the drawn order");
}

/// A full address no host equals selects nothing: Return must not connect to a longer one.
#[test]
fn a_full_address_no_host_equals_selects_nothing() {
    let host = |id: &str, address: &str| json!({"host_id": id, "label": id, "host": address, "user": "ops"});
    let mut app = opened_with(stub_with(vec![host("h41", "10.0.4.41")]));
    let search = |app: &mut App, text: &str| {
        app.cx.view.query = text.to_owned();
        changed(app);
    };
    for text in [
        "10.0.4.4",
        "root@10.0.4.41",
        "10.0.4.41:2222",
        "Ops@10.0.4.41",
    ] {
        search(&mut app, text);
        assert_eq!(list::cursor(&app), None, "{text}");
        let before = sent(&app).len();
        named(&mut app, NamedKey::Enter);
        assert_eq!(sent(&app).len(), before, "{text}: {:?}", sent(&app));
        assert!(
            launched(&app)
                .iter()
                .all(|(n, _)| !n.starts_with("remote."))
        );
    }
    for text in ["10.0.4.41", "ops@10.0.4.41", "h4"] {
        search(&mut app, text);
        assert_eq!(
            list::cursor(&app),
            Some(Cursor::Host("h41".into())),
            "{text}"
        );
    }
}

/// Recent follows the same rule: an entry that cannot be replayed opens Quick Connect with its
/// address rather than connecting.
#[test]
fn a_recent_entry_that_cannot_be_replayed_is_not_connected() {
    let typed = json!({"enabled": true, "hosts": [{"id": "t1", "display": "deploy@old.example",
        "other_options": true, "replay": false, "last_ms": 5}]});
    let mut app = opened_with(stub_with(vec![]).with("host.typed_list", typed));
    set_page(&mut app, Page::Recent);
    assert_eq!(list::cursor(&app), Some(Cursor::Typed("t1".into())));
    named(&mut app, NamedKey::Enter);
    assert!(
        sent(&app).iter().all(|(n, _)| n != "remote.open_typed"),
        "{:?}",
        sent(&app)
    );
    let asked = app.cx.request.clone().expect("asked");
    assert_eq!(asked.text.as_deref(), Some("deploy@old.example"));
    assert_eq!(app.overlay, Overlay::QuickConnect);
}

#[test]
fn a_search_too_long_to_read_says_so_and_selects_nothing() {
    let mut app = opened_with(stub_with(vec![
        json!({"host_id": "h1", "label": "a".repeat(10), "host": "a.example"}),
    ]));
    app.cx_text(&"a".repeat(4097));
    assert_eq!(app.cx.view.query.len(), 4097, "nothing cut");
    assert_eq!(list::cursor(&app), None);
    let before = sent(&app).len();
    named(&mut app, NamedKey::Enter);
    assert_eq!(sent(&app).len(), before);
}

#[test]
fn a_search_between_names_that_differ_only_in_case_follows_the_exact_one() {
    let host = |id: &str, label: &str| json!({"host_id": id, "label": label, "host": format!("{id}.example")});
    let mut app = opened_with(stub_with(vec![host("h1", "Web"), host("h2", "web")]));
    for (text, want) in [("web", Some("h2")), ("Web", Some("h1")), ("WEB", None)] {
        app.cx.view.query = text.to_owned();
        changed(&mut app);
        let want = want.map(|id| Cursor::Host(id.into()));
        assert_eq!(list::cursor(&app), want, "{text}");
    }
}

#[test]
fn a_search_between_bare_addresses_that_differ_only_in_case_follows_the_exact_one() {
    let host = |id: &str, name: &str| json!({"host_id": id, "label": id, "host": name});
    let mut app = opened_with(stub_with(vec![host("h1", "Db"), host("h2", "db")]));
    for (text, want) in [("db", Some("h2")), ("Db", Some("h1")), ("DB", None)] {
        app.cx.view.query = text.to_owned();
        changed(&mut app);
        let want = want.map(|id| Cursor::Host(id.into()));
        assert_eq!(list::cursor(&app), want, "{text}");
    }
}

/// A name the text is beats an address the text is.
#[test]
fn a_search_that_is_one_hosts_name_and_anothers_address_follows_the_name() {
    let host =
        |id: &str, label: &str, name: &str| json!({"host_id": id, "label": label, "host": name});
    let mut app = opened_with(stub_with(vec![
        host("h1", "alpha", "web"),
        host("h2", "web", "10.0.0.2"),
    ]));
    app.cx.view.query = "web".into();
    changed(&mut app);
    assert_eq!(list::cursor(&app), Some(Cursor::Host("h2".into())));
}

/// Core reads a group whole and without regard to case, beyond ASCII too: so does the question
/// before a change takes a protection away.
#[test]
fn moving_into_a_group_that_differs_only_in_case_keeps_its_label() {
    let mut app = opened_with(stub_with(vec![json!({"host_id": "h1", "label": "db",
        "host": "db.example", "environment_label": {"name": "prod", "display": "prod",
        "protected": true}})]));
    app.cx.view.data.labels = vec![Label {
        name: "prod".into(),
        display: "prod".into(),
        protected: true,
        groups: vec!["\u{c9}quipe".into()],
    }];
    let ids = ["h1".to_owned()];
    let asks =
        |group: &str| menus::losing_protection(&app, &ids, None, Some(Some(group))).is_some();
    assert!(!asks("\u{e9}quipe"));
    assert!(asks("equipe"));
}

/// The search that is a remembered entry's whole text picks it, never a host in another case;
/// and one in another case waits for the config that was never read.
#[test]
fn a_search_waits_for_the_config_and_never_passes_over_a_remembered_name() {
    let web = || vec![json!({"host_id": "h1", "label": "Web", "host": "a.example"})];
    let lossy = json!({"hosts": [{"id": "t1", "display": "web", "host": "web",
        "replay": false, "other_options": true, "last_ms": 5}]});
    let mut app = opened_with(stub_with(web()).with("host.typed_list", lossy));
    // Where remembered entries are listed it is the one picked; where they are not, nothing.
    for (page, want) in [
        (Page::All, None),
        (Page::Recent, Some(Cursor::Typed("t1".into()))),
    ] {
        let named = format!("{page:?}");
        app.cx.view.page = page;
        app.cx.view.query = "web".into();
        changed(&mut app);
        assert_eq!(list::cursor(&app), want, "{named}");
    }

    let mut app = opened_with(stub_with(web()));
    crate::app::cx::quick::stub_reads(&mut app);
    app.cx_text("web");
    assert_eq!(list::cursor(&app), None);
    let asked = crate::app::cx::quick::reads_asked(&app);
    assert!(
        asked.contains(&"host.import_ssh_config".to_owned()),
        "{asked:?}"
    );
    press_key(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Named(NamedKey::Enter),
        None,
    );
    assert!(sent_named(&app, "remote.open_session").is_empty());
    app.cx_answered(
        "host.import_ssh_config",
        &json!({"error": {"code": "internal", "message": "no"}}),
    );
    // The read failed, so the only name is taken, and the Return that waited runs it.
    assert_eq!(list::cursor(&app), Some(Cursor::Host("h1".into())));
    assert_eq!(
        sent_named(&app, "remote.open_session").len(),
        1,
        "{:?}",
        sent(&app)
    );
}

#[test]
fn a_search_an_unread_config_may_beat_selects_nothing_until_it_answers_or_fails() {
    let mut app = opened_with(stub_with(vec![
        json!({"host_id": "h1", "label": "one", "host": "web", "user": "deploy"}),
    ]));
    crate::app::cx::quick::stub_reads(&mut app);
    app.cx_text("web");
    assert_eq!(list::cursor(&app), None);
    let asked = crate::app::cx::quick::reads_asked(&app);
    assert!(
        asked.contains(&"host.import_ssh_config".to_owned()),
        "{asked:?}"
    );
    press_key(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Named(NamedKey::Enter),
        None,
    );
    assert!(sent_named(&app, "remote.open_session").is_empty());
    app.cx_answered(
        "host.import_ssh_config",
        &json!({"error": {"code": "internal", "message": "no"}}),
    );
    assert_eq!(list::cursor(&app), Some(Cursor::Host("h1".into())));
    assert_eq!(
        sent_named(&app, "remote.open_session").len(),
        1,
        "{:?}",
        sent(&app)
    );
}

/// The Connections search: the same five, with the replies Core really gives.
#[test]
fn the_search_never_opens_another_case_and_never_leaves_return_dead() {
    let host = |label: &str, name: &str| json!({"host_id": "h1", "label": label, "host": name, "user": "deploy"});
    let core = |text: &str, user: Option<&str>, exact: bool| {
        json!({"kind": "address", "display": text, "user": user, "host": "web",
            "saved_host_id": "h1", "saved_exact": exact})
    };
    let open = |app: &mut App| {
        press_key(
            app,
            ModifiersState::empty(),
            WinitKey::Named(NamedKey::Enter),
            None,
        );
        !sent_named(app, "remote.open_session").is_empty()
    };
    let search = |stub: Stub, text: &str, config: Value| {
        let mut app = opened_with(stub);
        crate::app::cx::quick::stub_reads(&mut app);
        app.cx_text(text);
        if crate::app::cx::quick::reads_asked(&app).contains(&"host.import_ssh_config".to_owned()) {
            app.cx_answered("host.import_ssh_config", &config);
        }
        app
    };
    let alias = json!({"candidates": [{"alias": "web", "status": "new", "effective": {}}]});
    let skipped = json!({"candidates": [{"alias": "web", "status": "skipped"}]});
    // G1 and G2.
    let stub = stub_with(vec![host("one", "Web")]).with(
        "host.read_address",
        core("deploy@web", Some("deploy"), false),
    );
    assert!(!open(&mut search(stub, "deploy@web", alias)));
    let stub = stub_with(vec![host("Web", "a.example")])
        .with("host.read_address", core("web", None, false));
    assert!(!open(&mut search(stub, "web", skipped)));
    // G3: only Core can match it.
    let stub = stub_with(vec![host("one", "a.example")])
        .with("host.read_address", core("web", None, true));
    assert!(open(&mut search(stub, "web", json!({"candidates": []}))));
    // G4: an entry typed with 22, on the page that lists remembered hosts.
    let entry = json!({"hosts": [{"id": "t1", "display": "web", "host": "web", "port": 22,
        "replay": true, "last_ms": 5}]});
    let mut app = opened_with(stub_with(Vec::new()).with("host.typed_list", entry));
    crate::app::cx::quick::stub_reads(&mut app);
    app.cx.view.page = Page::Recent;
    app.cx_text("web:22");
    app.cx_answered("host.import_ssh_config", &json!({"candidates": []}));
    assert_eq!(list::cursor(&app), Some(Cursor::Typed("t1".into())));
    // G5: the remembered entries cannot be read once: a second failure ends the wait.
    let stub = stub_with(vec![host("Web", "a.example")])
        .with("host.read_address", core("web", None, false));
    let mut app = opened_with(stub);
    let view_stub = app.cx.view.stub.as_mut().expect("stub");
    view_stub.replies.insert(
        "host.typed_list".into(),
        Err(ErrorBody::new("busy", "busy")),
    );
    app.cx.view.data.typed_known = false;
    read_typed(&mut app);
    crate::app::cx::quick::stub_reads(&mut app);
    app.cx_text("web");
    app.cx_answered("host.import_ssh_config", &json!({"candidates": []}));
    assert!(!open(&mut app), "held while one more read is due");
    app.cx_tick(std::time::Instant::now() + std::time::Duration::from_secs(5));
    assert_eq!(sent_named(&app, "remote.open_session").len(), 1);
}

/// The file is named again while Return is held: its read starts again, so the Return ends.
#[test]
fn a_held_return_survives_the_config_being_named_again() {
    let saved = json!({"host_id": "h1", "label": "Web", "host": "a.example", "user": "deploy"});
    let read = json!({"kind": "address", "display": "web", "user": null, "host": "web",
        "saved_host_id": "h1", "saved_exact": false});
    let stub = stub_with(vec![saved]).with("host.read_address", read);
    let mut app = opened_with(stub);
    crate::app::cx::quick::stub_reads(&mut app);
    app.cx_text("web");
    let reads = |app: &App| {
        crate::app::cx::quick::reads_asked(app)
            .iter()
            .filter(|name| *name == "host.import_ssh_config")
            .count()
    };
    assert_eq!(reads(&app), 1);
    press_key(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Named(NamedKey::Enter),
        None,
    );
    for (event, asked) in [("config.reloaded", 2), ("events.gap", 3)] {
        app.cx_event(&json!({"kind": event, "data": {}}));
        assert_eq!(reads(&app), asked, "{event}");
        assert!(
            sent_named(&app, "remote.open_session").is_empty(),
            "{event}"
        );
    }
    // The new file names nothing like it, so the saved host is the one.
    app.cx_answered("host.import_ssh_config", &json!({"candidates": []}));
    assert_eq!(sent_named(&app, "remote.open_session").len(), 1);
}

/// The count beside Agent Access is every grant the page has a row for, whether it names a host,
/// a context or neither and reaches all.
#[test]
fn agent_access_counts_every_grant_that_reaches_a_host_or_a_context() {
    let grant = |id: &str, hosts: &str, contexts: &str, named: Value| {
        let mut grant = json!({"token_id": id, "label": id, "active": true,
            "remote": {"hosts": hosts, "kube_contexts": contexts, "host_can": [],
                "kube_can": [], "destination_can": [], "destinations": []}});
        for (key, value) in named.as_object().into_iter().flatten() {
            grant[key] = value.clone();
        }
        grant
    };
    let tokens = json!([
        grant("all", "all", "all", json!({})),
        grant("host", "listed", "none", json!({"hosts": ["h1"]})),
        grant(
            "context",
            "none",
            "listed",
            json!({"kube_contexts": ["dev"]})
        ),
        grant("panes", "none", "none", json!({"panes": ["p1"]})),
    ]);
    let app = opened_with(stub_with(Vec::new()).with("token.list", tokens));
    assert_eq!(app.cx.view.data.grants, Some(3));
}

/// After the wheel, the lit row of a page menu is one that shows.
#[test]
fn the_wheel_leaves_the_lit_row_of_a_page_menu_in_sight() {
    let mut app = app_at(500, stub(), manage());
    app.viewport_size = (500, 300);
    menus::open(&mut app, MenuKind::Pages, None);
    named(&mut app, NamedKey::ArrowDown);
    let at = |app: &App| app.cx.view.menu.as_ref().expect("menu").at.expect("lit");
    let before = at(&app);
    app.pointer = (0.0, 0.0);
    wheel(&mut app, MouseScrollDelta::LineDelta(0.0, -60.0));
    assert!(at(&app) > before, "{} {before}", at(&app));
}

#[path = "view_reuse_tests.rs"]
mod reuse;

#[path = "view_pages_tests.rs"]
mod pages_listed;

/// Each host a change was refused for is named.
#[path = "view_refused_tests.rs"]
mod refused_hosts;

#[test]
fn leaving_the_connections_search_cancels_its_held_return() {
    let saved = json!({"host_id": "h1", "label": "Web", "host": "a.example", "user": "deploy"});
    let read = json!({"kind": "address", "display": "web", "user": null, "host": "web",
        "saved_host_id": "h1", "saved_exact": false});
    let mut app = opened_with(stub_with(vec![saved]).with("host.read_address", read));
    crate::app::cx::quick::stub_reads(&mut app);
    app.cx_text("web");
    named(&mut app, NamedKey::Enter);
    assert!(app.cx.view.held.is_some());
    named(&mut app, NamedKey::Tab);
    assert_ne!(app.cx.view.focus, Column::List);
    app.cx_answered("host.import_ssh_config", &json!({"candidates": []}));
    assert!(sent_named(&app, "remote.open_session").is_empty());
}
