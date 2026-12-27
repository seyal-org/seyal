//! The pages' reads go to the worker: what is drawn meanwhile, and which answer counts.

use super::*;

/// Drawing and reading aloud use what is kept: no service request is made from them.
#[test]
fn drawing_a_page_asks_the_service_nothing() {
    for shown in [Page::Forwards, Page::Agents, Page::Activity] {
        let app = activity_app();
        let mut scene = UiScene::default();
        super::draw(&app, &mut scene, shown.clone(), AREA);
        accessible(&app, shown.clone());
        assert!(sent(&app).is_empty(), "{shown:?}: {:?}", sent(&app));
    }
}

fn held() -> App {
    let mut app = activity_app();
    app.cx.pages.0.borrow_mut().stub.as_mut().unwrap().held = true;
    app.overlay = crate::app::Overlay::ConnectionsView;
    app.cx.view.page = Page::Forwards;
    app
}

/// The reads out now, taken from the stand-in.
fn out(app: &App) -> Vec<(String, Value, Value)> {
    let mut state = app.cx.pages.0.borrow_mut();
    std::mem::take(&mut state.stub.as_mut().unwrap().out)
}

fn names(reads: &[(String, Value, Value)]) -> Vec<&str> {
    reads.iter().map(|r| r.0.as_str()).collect()
}

fn answer(app: &mut App, reads: Vec<(String, Value, Value)>) {
    for (name, reply, asked) in reads {
        deliver(app, &name, reply, &asked);
    }
}

fn now(app: &App) -> Vec<String> {
    words(&lines(app, &Scope::Page(Page::Forwards)))
}

#[test]
fn the_frame_asks_the_worker_and_draws_loading_then_old_until_answered() {
    let mut app = held();
    app.cx_reads();
    let first = out(&app);
    assert_eq!(
        names(&first),
        [
            "token.list",
            "connections.environments",
            "host.list",
            "forward.rule_list",
            "forward.list"
        ]
    );
    app.cx_reads();
    assert!(out(&app).is_empty(), "one round at a time");
    let shown = now(&app);
    assert_eq!(shown[1..], [READING.to_owned()], "{shown:?}");
    // The stand-in lists rules only by host, as an older service does: asked host by host.
    answer(&mut app, first);
    let per_host = out(&app);
    assert_eq!(per_host.len(), 4, "{:?}", names(&per_host));
    answer(&mut app, per_host);
    assert!(says(
        &lines(&app, &Scope::Page(Page::Forwards)),
        "Orders database"
    ));
    // Read again: what is there stays, marked, and a failure keeps it and says so.
    changed(&mut app);
    app.cx_reads();
    let mut again = out(&app);
    assert_eq!(
        names(&again),
        ["token.list", "connections.environments", "host.list"],
        "bulk not tried again"
    );
    let shown = now(&app);
    assert!(
        shown.iter().any(|w| w.starts_with("Orders database")),
        "{shown:?}"
    );
    assert_eq!(shown.last().unwrap(), UPDATING);
    again[2].1 = json!({"error": {"code": "busy", "message": "the service is busy"}});
    answer(&mut app, again);
    let shown = now(&app);
    assert!(
        shown.iter().any(|w| w.starts_with("Orders database")),
        "{shown:?}"
    );
    assert!(
        shown.contains(&"Could not read your saved hosts: the service is busy".to_owned()),
        "{shown:?}"
    );
    assert!(!shown.contains(&UPDATING.to_owned()));
}

#[test]
fn a_service_that_lists_every_host_is_asked_twice_not_twice_per_host() {
    let mut app = held();
    app.cx_reads();
    let mut reads = out(&app);
    let rows = |mut rules: Value, host: &str| {
        for rule in rules.as_array_mut().unwrap() {
            rule["host_id"] = json!(host);
        }
        rules.as_array().unwrap().clone()
    };
    let mut all = rows(rules_one(), "h1");
    all.extend(rows(rules_two(), "h2"));
    reads[3].1 = Value::Array(all);
    answer(&mut app, reads);
    assert!(out(&app).is_empty(), "nothing asked per host");
    let shown = now(&app);
    assert!(
        shown.iter().any(|w| w.starts_with("Orders database")),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|w| w.starts_with("SOCKS 1080")),
        "{shown:?}"
    );
}

#[test]
fn a_late_answer_of_an_older_read_is_dropped() {
    let mut app = held();
    app.cx_reads();
    let old = out(&app);
    closed(&mut app);
    app.cx_reads();
    let new = out(&app);
    answer(&mut app, old);
    assert_eq!(now(&app)[1..], [READING.to_owned()]);
    answer(&mut app, new);
    let per_host = out(&app);
    answer(&mut app, per_host);
    assert!(says(
        &lines(&app, &Scope::Page(Page::Forwards)),
        "Orders database"
    ));
    // The records of another caller filter are another read.
    app.cx.view.page = Page::Activity;
    app.cx_reads();
    let everyone = out(&app);
    app.cx.pages.0.borrow_mut().caller = 2;
    app.cx_reads();
    let agents = out(&app);
    assert_eq!(names(&agents), ["activity.remote_list"]);
    answer(&mut app, everyone);
    let scope = Scope::Page(Page::Activity);
    assert!(says(&lines(&app, &scope), READING));
    answer(&mut app, agents);
    assert!(says(&lines(&app, &scope), "deploy-bot"));
}

/// Host by host, a bounded number at a time: the window's action queue is never filled.
#[test]
fn many_hosts_are_asked_a_few_at_a_time() {
    let hosts: Vec<Value> = (0..40)
        .map(|i| host(&format!("m{i}"), &format!("many-{i}"), "connected", 1))
        .collect();
    let mut app = held();
    {
        let mut state = app.cx.pages.0.borrow_mut();
        let stub = state.stub.as_mut().unwrap();
        stub.replies
            .insert("host.list".to_owned(), Ok(Value::Array(hosts)));
    }
    app.cx_reads();
    let first = out(&app);
    answer(&mut app, first);
    let mut asked = Vec::new();
    loop {
        let batch = out(&app);
        if batch.is_empty() {
            break;
        }
        asked.push(batch.len());
        answer(&mut app, batch);
    }
    assert_eq!(asked, [32, 32, 16]);
    assert!(app.cx.pages.0.borrow().round.is_none());
}

/// The window's own frame is what asks.
#[test]
fn a_frame_of_the_view_asks_the_worker() {
    let mut app = held();
    app.force_dirty = true;
    app.sync();
    assert!(names(&out(&app)).contains(&"host.list"));
}

fn hosts_are(app: &App, list: Value) {
    let mut state = app.cx.pages.0.borrow_mut();
    let stub = state.stub.as_mut().unwrap();
    stub.replies.insert("host.list".to_owned(), Ok(list));
}

/// A press while the records are read again acts on them as they are now, not on what is kept.
#[test]
fn a_press_during_a_read_acts_on_current_records() {
    let down = |state: &str| {
        json!([
            host("h1", "orders-db", state, 3),
            host("h2", "staging-web", "disconnected", 2),
        ])
    };
    let failed = json!([
        host("h1", "orders-db", "connected", 3),
        host("h2", "staging-web", "auth_failed", 2),
    ]);
    for (list, rule_host, want) in [
        (down("disconnected"), "h1", json!({"host_id": "h1"})),
        (failed, "h2", json!({"host_id": "h2", "force": true})),
    ] {
        let mut app = app();
        page(&mut app, Page::Forwards);
        hosts_are(&app, list);
        app.cx.pages.0.borrow_mut().stub.as_mut().unwrap().held = true;
        changed(&mut app);
        reads::wanted(&mut app, &Scope::Page(Page::Forwards));
        assert!(!out(&app).is_empty(), "the round is out");
        turn_on(&mut app, rule_host, "r2");
        assert_eq!(launched(&app), [("host.connect".to_owned(), want)]);
    }
}
