//! The host's panel against the stand-in for Core: a switch reached by Tab and by click, the
//! rules that wait for a connection and the keys left out. Moved out of `pages_tests.rs` unchanged.

use super::*;

/// The Connections view on a saved host's Forwards tab; what the tab asks goes to the stand-in.
fn tab_app() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1488, 846);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.animations = false;
    app.window_focused = true;
    let added = app.call(
        "host.add",
        json!({"label": "orders-db", "host": "orders-db.example", "user": "ops"}),
    );
    let id = added["host_id"].as_str().expect("host").to_owned();
    let rules = json!([{"rule_id": "r2", "kind": "local", "listen_port": 8080,
        "target_port": 80, "label": "Admin page", "state": "closed"}]);
    app.cx.pages.0.borrow_mut().stub = Some(
        Stub::default()
            .with("host.list", json!([host(&id, "orders-db", "connected", 1)]))
            .with("forward.rule_list", rules)
            .with("forward.list", json!([])),
    );
    app.cx_ask(json!({"view": "manage", "host_id": id, "tab": "forwards"}));
    app.cx_reads();
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1488.0, 846.0);
    app
}

fn view_key(app: &mut App, key: NamedKey) {
    app.cx_key(&WinitKey::Named(key), None);
}

fn opened_rules(app: &App) -> usize {
    launched(app)
        .iter()
        .filter(|(name, params)| name == "forward.open" && params["rule_id"] == "r2")
        .count()
}

#[test]
fn a_switch_in_a_host_tab_is_reached_by_tab_and_toggled_by_key() {
    let mut app = tab_app();
    // From the list into the panel and on until the switch has the keyboard.
    let mut spoken = Vec::new();
    for _ in 0..12 {
        view_key(&mut app, NamedKey::Tab);
        if crate::app::cx::panel::in_tab(&app) {
            break;
        }
        spoken.push(
            app.cx_accessible()
                .rows
                .iter()
                .find(|r| r.2)
                .map(|r| r.1.clone()),
        );
    }
    assert!(crate::app::cx::panel::in_tab(&app), "{spoken:?}");
    let lit: Vec<String> = app
        .cx_accessible()
        .rows
        .into_iter()
        .filter(|r| r.2)
        .map(|r| r.1)
        .collect();
    assert!(
        lit.iter().any(|w| w == "Admin page, switch, off"),
        "{lit:?}"
    );
    view_key(&mut app, NamedKey::Enter);
    assert_eq!(opened_rules(&app), 1, "{:?}", launched(&app));
    // Answered, the switch may be pressed again.
    let mut reply = json!({});
    crate::app::cx::requests::attach(&mut reply, &json!({"once": "forward.open h1 r2"}));
    app.cx_answered("forward.open", &reply);
    view_key(&mut app, NamedKey::Space);
    assert_eq!(opened_rules(&app), 2);
    // Tab goes on to the row's menu, the footer button, and out of the tab.
    for _ in 0..3 {
        view_key(&mut app, NamedKey::Tab);
    }
    assert!(!crate::app::cx::panel::in_tab(&app));
}

#[test]
fn a_click_on_a_switch_in_a_host_tab_toggles_it() {
    let mut app = tab_app();
    let (area, scope) = {
        let state = app.cx.pages.0.borrow();
        (state.area, state.shown.clone().expect("the tab was drawn"))
    };
    assert!(matches!(scope, Scope::Tab(_, Tab::Forwards)), "{scope:?}");
    let lines = lines(&app, &scope);
    let placed = paint::place(&lines, area, 0.0);
    let (at, _) = placed
        .iter()
        .zip(&lines)
        .find(|(_, l)| l.words().starts_with("Admin page"))
        .expect("the rule");
    let [x, y, w, h] = at.controls[0];
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
    assert!(app.cx_click());
    assert_eq!(opened_rules(&app), 1, "{:?}", launched(&app));
}

pub(super) fn failing(app: &App, name: &str) {
    let mut state = app.cx.pages.0.borrow_mut();
    let stub = state.stub.as_mut().expect("stub");
    let busy = seyal_protocol::ErrorBody::new("busy", "the service is busy");
    stub.replies.insert(name.to_owned(), Err(busy));
}

pub(super) fn says(lines: &[Line], words_: &str) -> bool {
    words(lines).iter().any(|line| line.contains(words_))
}

#[test]
fn agent_access_never_says_nobody_can_reach_the_hosts_when_it_could_not_read() {
    let mut app = app();
    failing(&app, "token.list");
    let shown = page(&mut app, Page::Agents);
    assert!(says(
        &shown,
        "Could not read what agents can reach: the service is busy"
    ));
    assert!(!says(&shown, "No agent grant"));
    assert!(!says(&tab(&mut app, "h2", Tab::Agents), "No agent grant"));
    // It is read again once due, and then what Core says is shown.
    let stub = app.cx.pages.0.borrow_mut().stub.as_mut().map(|stub| {
        stub.replies.insert("token.list".into(), Ok(grants()));
    });
    assert!(stub.is_some());
    assert!(app.cx_tick(Instant::now()).is_some(), "not yet due");
    app.cx_tick(Instant::now() + Duration::from_secs(3));
    let shown = page(&mut app, Page::Agents);
    assert!(says(&shown, "deploy-bot") && !says(&shown, "Could not read"));
    // A later failure keeps what was read.
    failing(&app, "token.list");
    changed(&mut app);
    let shown = page(&mut app, Page::Agents);
    assert!(says(&shown, "deploy-bot") && says(&shown, "Could not read"));
}

#[test]
fn a_record_that_cannot_be_read_is_not_an_empty_record() {
    let mut app = app();
    failing(&app, "activity.remote_list");
    let shown = page(&mut app, Page::Activity);
    assert!(says(&shown, "Could not read the record of remote activity"));
    assert!(!says(&shown, NOTHING_RAN));
    failing(&app, "host.list");
    changed(&mut app);
    let shown = page(&mut app, Page::Forwards);
    assert!(says(&shown, "Could not read your saved hosts") && !says(&shown, NO_FORWARDS));
}

/// Cancel on a connect that a forward switch started: its rule is forgotten, the `cancelled`
/// answer shows nothing and opens nothing, and another host's connect is left as it is.
#[test]
fn cancel_leaves_no_pending_forward_and_nothing_launches_on_the_answer() {
    let cancelled = json!({"error": {"code": "cancelled", "message": "the connect was cancelled"}});
    let connected = json!([host("h2", "staging-web", "connected", 2)]);
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "SOCKS 1080, switch, off");
    app.conn.connecting.insert("h3".to_owned());
    super::super::super::quick::cancel_connect(&mut app, "h2");
    assert!(!app.conn.connecting.contains("h2"));
    assert!(app.cx.pages.0.borrow().pending.is_empty());
    assert!(
        app.cx_answered("host.connect", &cancelled),
        "no failure is shown"
    );
    assert!(
        app.conn.connecting.contains("h3"),
        "the other connect goes on"
    );
    let stub_up = |app: &mut App| {
        let mut state = app.cx.pages.0.borrow_mut();
        let stub = state.stub.as_mut().unwrap();
        stub.replies
            .insert("host.list".to_owned(), Ok(connected.clone()));
    };
    stub_up(&mut app);
    answered(&mut app, "host.connect", &json!({"state": "connected"}));
    assert_eq!(launched(&app).len(), 1, "{:?}", launched(&app));
    // Cancelled from elsewhere: the answer says which connect it was.
    let mut app = self::app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "SOCKS 1080, switch, off");
    let reply = connect_reply(&app, "h2", cancelled);
    assert!(app.cx_answered("host.connect", &reply));
    assert!(app.cx.pages.0.borrow().pending.is_empty());
    assert!(app.conn.connecting.is_empty());
}

pub(super) fn connect_reply(app: &App, host: &str, mut reply: Value) -> Value {
    let n = app.cx.pages.0.borrow().attempts[host];
    let mut asked = crate::app::cx::requests::tag("connect", n);
    asked["host"] = json!(host);
    reply["cx_asked"] = asked;
    reply
}

pub(super) fn two_down() -> App {
    let mut list = json!([
        host("h1", "orders-db", "disconnected", 3),
        host("h2", "staging-web", "disconnected", 2),
    ]);
    list[0]["forwards_open"] = json!(0);
    app_with(stub().with("host.list", list))
}

pub(super) fn now_up(app: &App, host_id: &str) {
    let up = json!([host(host_id, "up", "connected", 3)]);
    let mut state = app.cx.pages.0.borrow_mut();
    let stub = state.stub.as_mut().unwrap();
    stub.replies.insert("host.list".to_owned(), Ok(up));
}

/// One host's connect answering says nothing about another's.
#[test]
fn a_failed_connect_leaves_the_other_hosts_connecting_and_their_rules_pending() {
    let mut app = two_down();
    turn_on(&mut app, "h1", "r2");
    turn_on(&mut app, "h2", "r2");
    let failed = json!({"error": {"code": "auth_failed", "message": "denied"}});
    let reply = connect_reply(&app, "h2", failed);
    app.cx_answered("host.connect", &reply);
    app.hosts_answered();
    assert!(app.conn.connecting.contains("h1") && !app.conn.connecting.contains("h2"));
    now_up(&app, "h1");
    let reply = connect_reply(&app, "h1", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert_eq!(
        launched(&app).last().unwrap(),
        &(
            "forward.open".to_owned(),
            json!({"host_id": "h1", "rule_id": "r2"})
        )
    );
}

#[test]
fn keys_left_out_for_their_path_are_said_to_be_missing() {
    let mut app = app();
    let mut reply = key_list();
    reply["omitted"] = json!(1);
    reply["hosts"] = json!([{"host_id": "h1", "label": "db", "checked": true,
        "identity_files_omitted": 1, "identity_agent_omitted": false}]);
    reads::keys_answered(&mut app, &reply);
    let shown = page(&mut app, Page::Keys);
    assert!(says(
        &shown,
        "1 more key is not listed: too many keys, or its path is too long"
    ));
    assert!(says(
        &shown,
        "Some keys are not listed: a path in your SSH config is too long"
    ));
    let mut app = self::app();
    let mut reply = key_list();
    reply["hosts"] = json!([{"host_id": "h1", "identity_agent_omitted": true}]);
    reads::keys_answered(&mut app, &reply);
    assert!(says(
        &page(&mut app, Page::Keys),
        "Some keys are not listed"
    ));
}

fn status_reply(app: &App, state: &str) -> Value {
    let waits = app.cx.pages.0.borrow();
    let (n, _) = waits.waiting["h2"].asked.expect("asked");
    let mut asked = crate::app::cx::requests::tag("forward-wait", n);
    asked["host"] = json!("h2");
    json!({"host_id": "h2", "state": state, "cx_asked": asked})
}

/// The connect answered but the host does not show as up: it is read again a few times, and then
/// the rule is dropped and said so. It never opens on some later connect.
#[test]
fn a_rule_whose_host_never_shows_up_is_dropped_and_said() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert!(
        app.cx.pages.0.borrow().pending.is_empty(),
        "not left for later"
    );
    let mut now = Instant::now();
    for read in 1..=3 {
        now += Duration::from_millis(700);
        app.cx_tick(now);
        let asked = launched(&app)
            .iter()
            .filter(|(n, _)| n == "host.status")
            .count();
        assert_eq!(asked, read);
        let reply = status_reply(&app, "disconnected");
        app.cx_answered("host.status", &reply);
    }
    assert!(app.cx.pages.0.borrow().waiting.is_empty());
    let notice = app.notices.latest().expect("said");
    assert_eq!(
        notice.title.as_deref(),
        Some("The forward was not turned on")
    );
    // A later connect of the same host opens nothing of it.
    turn_on(&mut app, "h2", "r1");
    now_up(&app, "h2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert!(
        !launched(&app)
            .iter()
            .any(|(n, p)| n == "forward.open" && p["rule_id"] == "r2")
    );
}

#[test]
fn a_rule_whose_host_shows_up_on_a_later_read_is_opened() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    app.cx_tick(Instant::now() + Duration::from_millis(700));
    now_up(&app, "h2");
    let reply = status_reply(&app, "connected");
    app.cx_answered("host.status", &reply);
    assert_eq!(
        launched(&app).last().unwrap(),
        &(
            "forward.open".to_owned(),
            json!({"host_id": "h2", "rule_id": "r2"})
        )
    );
}

#[test]
fn a_key_whose_path_cannot_be_shown_is_left_out_and_said() {
    let mut app = app();
    let mut reply = key_list();
    reply["keys"][0]["file"] = json!("/nowhere/.ssh/id\u{200b}x");
    reads::keys_answered(&mut app, &reply);
    let shown = page(&mut app, Page::Keys);
    assert!(says(
        &shown,
        "1 key is not listed: a path holds characters that cannot be shown"
    ));
    assert!(!words(&shown).iter().any(|w| w.starts_with("idx")));
}

fn status_reads(app: &App) -> usize {
    launched(app)
        .iter()
        .filter(|(n, _)| n == "host.status")
        .count()
}

/// One read is out at a time; one that never answers ends the wait after ten seconds.
#[test]
fn a_read_that_is_out_is_not_asked_again_and_one_that_never_answers_ends() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    let start = Instant::now();
    for after in [700, 1400, 2100, 2800, 9000] {
        app.cx_tick(start + Duration::from_millis(after));
    }
    assert_eq!(status_reads(&app), 1);
    assert!(!app.cx.pages.0.borrow().waiting.is_empty());
    app.cx_tick(start + Duration::from_secs(12));
    assert!(app.cx.pages.0.borrow().waiting.is_empty());
    assert_eq!(
        app.notices.latest().expect("said").title.as_deref(),
        Some("The forward was not turned on")
    );
}

#[test]
fn turning_on_a_second_rule_keeps_the_one_already_waiting() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    turn_on(&mut app, "h2", "r1");
    app.cx_tick(Instant::now() + Duration::from_millis(700));
    now_up(&app, "h2");
    let reply = status_reply(&app, "connected");
    app.cx_answered("host.status", &reply);
    assert!(
        launched(&app)
            .iter()
            .any(|(n, p)| n == "forward.open" && p["rule_id"] == "r2"),
        "{:?}",
        launched(&app)
    );
}

/// An open rule that was edited says what still runs, and how to apply the edit; one that was
/// not says nothing more.
#[test]
fn an_edited_open_rule_says_to_turn_it_off_and_on() {
    const NOTE: &str = "Edited; turn it off and on to apply";
    let live = |listen: &str, target: &str, exposed: bool| {
        json!([{"forward_id": "f1", "kind": "local", "listen": listen, "target": target,
            "exposed": exposed, "rule_id": "r1", "state": "open"}])
    };
    for (listen, target, exposed, edited) in [
        ("127.0.0.1:5432", "127.0.0.1:5432", false, false),
        ("127.0.0.1:5433", "127.0.0.1:5432", false, true),
        ("127.0.0.1:5432", "10.0.0.1:5432", false, true),
        ("127.0.0.1:5432", "127.0.0.1:5432", true, true),
        ("127.0.0.1:5432", "Localhost:5432", false, true),
    ] {
        let mut app = app_with(stub().with("forward.list", live(listen, target, exposed)));
        let shown = words(&page(&mut app, Page::Forwards));
        assert_eq!(
            shown.contains(&NOTE.to_owned()),
            edited,
            "{listen} {target} {exposed}: {shown:?}"
        );
        let spoken: Vec<String> = accessible(&app, Page::Forwards)
            .into_iter()
            .map(|r| r.1)
            .collect();
        assert_eq!(spoken.contains(&NOTE.to_owned()), edited, "{spoken:?}");
        let port = listen.rsplit_once(':').unwrap().1;
        assert!(
            spoken
                .iter()
                .any(|w| w.starts_with("Orders database, ") && w.contains(port)),
            "{spoken:?}"
        );
        assert_eq!(
            spoken.iter().any(|w| w.contains("all interfaces")),
            exposed,
            "{spoken:?}"
        );
        app.form = None;
    }
}

fn incomplete_keys() -> Value {
    json!({"dir": "/nowhere/.ssh", "incomplete": true, "keys": [
        {"file": "/nowhere/.ssh/late", "type": null, "fingerprint": null, "in_agent": false,
         "passphrase": "unknown", "hosts": []}
    ], "agents": [{"socket": "/s", "source": "environment", "state": "not_checked",
        "keys": [], "hosts": []}],
    "hosts": [{"host_id": "h1", "checked": false}]})
}

#[test]
fn a_key_that_was_not_checked_is_never_said_to_be_unloaded_or_unused() {
    let mut app = app();
    reads::keys_answered(&mut app, &incomplete_keys());
    let shown = words(&page(&mut app, Page::Keys));
    assert_eq!(
        shown[1],
        "late, Not known, Hosts not checked \u{b7} Key agent: Not known."
    );
}

fn host_state(app: &mut App, host: &str, state: &str) {
    app.cx_event(&json!({"kind": "host.state", "data": {"host_id": host, "state": state}}));
}

fn opened(app: &App, rule: &str) -> bool {
    launched(app)
        .iter()
        .any(|(n, p)| n == "forward.open" && p["rule_id"] == rule)
}

fn not_turned_on_notice(app: &App) -> bool {
    app.notices
        .latest()
        .is_some_and(|n| n.title.as_deref() == Some("The forward was not turned on"))
}

/// A rule waiting for its host belongs to the connection it was asked for.
#[test]
fn a_disconnect_drops_a_waiting_rule_and_says_so() {
    // While the host is read again after the connect answered, and while the connect is out.
    for (answered_first, state) in [
        (true, "disconnected"),
        (true, "failed"),
        (false, "disconnected"),
    ] {
        let mut app = two_down();
        turn_on(&mut app, "h2", "r2");
        let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
        if answered_first {
            app.cx_answered("host.connect", &reply);
        }
        host_state(&mut app, "h2", state);
        assert!(not_turned_on_notice(&app), "{answered_first} {state}");
        // A later connection opens nothing of it.
        now_up(&app, "h2");
        app.cx_answered("host.connect", &reply);
        app.cx_tick(Instant::now() + Duration::from_millis(700));
        assert_eq!(status_reads(&app), 0, "{answered_first} {state}");
        assert!(!opened(&app, "r2"), "{:?}", launched(&app));
    }
}
