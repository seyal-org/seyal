//! A switch pressed again before the answer asks nothing more.

use super::*;

fn count(app: &App, name: &str) -> usize {
    let all = sent(app).into_iter().chain(launched(app));
    all.filter(|(n, _)| n == name).count()
}

#[test]
fn a_switch_pressed_twice_opens_once() {
    // `h1` is connected, `h2` is not: its sign-in is asked once too.
    for (host, rule, asked) in [("h1", "r2", "forward.open"), ("h2", "r1", "host.connect")] {
        let mut app = app();
        let _ = page(&mut app, Page::Forwards);
        for _ in 0..2 {
            turn_on(&mut app, host, rule);
        }
        assert_eq!(count(&app, asked), 1, "{host}");
    }
}

/// A refused forward says why at the field it is about, else over the buttons.
#[test]
fn a_refused_forward_says_why_where_it_belongs() {
    let (mut app, _) = app_with_real_tabs(1);
    let added = app.call(
        "host.add",
        json!({"label": "db", "host": "db.example", "user": "ops"}),
    );
    let id = added["host_id"].as_str().expect("host").to_owned();
    app.call(
        "forward.rule_add",
        json!({"host_id": id, "kind": "local", "listen_port": 8080, "target_port": 80}),
    );
    let form = |host: &str, listen: &str, to: &str| {
        let mut form = forward_form::new_form(host, "db");
        for field in &mut form.fields {
            match field.key.as_str() {
                "listen_port" => field.text = listen.into(),
                "target_port" => field.text = "80".into(),
                "target_host" => field.text = to.into(),
                _ => {}
            }
        }
        form
    };
    for (to, listen, key) in [
        ("", "8080", "listen_port"),
        ("no good", "8081", "target_host"),
    ] {
        submit(&mut app, form(&id, listen, to));
        let shown = app.form.take().expect("the form stays");
        let at = &shown.fields[shown.focus];
        assert_eq!(at.key, key, "{to} {listen}");
        let why = at.error.clone().expect("why");
        assert_eq!(app.announcement_now(), why);
    }
    submit(&mut app, form("h999", "8082", ""));
    let shown = app.form.take().expect("the form stays");
    assert!(shown.fields.iter().all(|f| f.error.is_none()));
    let why = forward_form::refusal(&shown).expect("over the buttons");
    assert_eq!(app.announcement_now(), why);
}

/// As Return on the form's button does: the form stays up while it is run.
fn submit(app: &mut App, form: crate::app::form::Form) {
    app.form = Some(form.clone());
    app.forward_form_run(form);
}

/// Cancel, then the same switch on again at once: what the first attempt still says is not about
/// the second.
#[test]
fn the_first_attempts_cancel_does_not_clear_the_second() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let cancelled = json!({"error": {"code": "cancelled", "message": "the connect was cancelled"}});
    let first = connect_reply(&app, "h2", cancelled);
    crate::app::cx::quick::cancel_connect(&mut app, "h2");
    turn_on(&mut app, "h2", "r2");
    app.cx_event(&json!({"kind": "host.state",
        "data": {"host_id": "h2", "state": "disconnected", "cancelled": true}}));
    app.cx_answered("host.connect", &first);
    assert!(app.conn.connecting.contains("h2"));
    assert_eq!(app.cx.pages.0.borrow().pending.len(), 1);
    now_up(&app, "h2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert_eq!(launched(&app).last().unwrap().0, "forward.open");
}

#[test]
fn the_new_forward_form_fits_a_low_window_and_shows_what_has_the_keyboard() {
    for height in [360.0_f32, 420.0, 480.0] {
        let mut form = forward_form::new_form("h1", "orders-db");
        let stops = form.fields.len() + 2;
        for stop in 0..stops {
            form.focus = stop.min(form.fields.len());
            if stop == form.fields.len() {
                form.focus = form.submit_stop();
            } else if stop > form.fields.len() {
                form.focus = form.cancel_stop();
            }
            let layout = forward_form::layout(&form, 640.0, height);
            let [_, top, _, tall] = layout.panel;
            assert!(
                top >= 0.0 && top + tall <= height,
                "{height} {:?}",
                layout.panel
            );
            for rect in [layout.run, layout.cancel] {
                assert!(rect[1] >= top && rect[1] + rect[3] <= top + tall);
            }
            if let Some(field) = layout.fields.iter().find(|f| f.index == form.focus) {
                let rect = field.options.get(form.fields[field.index].index);
                let rect = rect.copied().unwrap_or(field.control);
                assert!(
                    rect[3] > 0.0 && rect[1] >= top && rect[1] + rect[3] <= layout.run[1],
                    "{height} {} {rect:?} {:?}",
                    form.fields[field.index].key,
                    layout.run
                );
            } else {
                assert!(
                    form.focus >= form.fields.len(),
                    "{height} {stop}: not shown"
                );
            }
        }
    }
}

/// F4.3: the sentence makes the rule where the person is: the view stays up on its page, and the
/// new rule is among the host's.
#[test]
fn a_new_forward_is_made_without_leaving_the_page() {
    let (mut app, _) = app_with_real_tabs(1);
    let added = app.call(
        "host.add",
        json!({"label": "db", "host": "db.example", "user": "ops"}),
    );
    let id = added["host_id"].as_str().expect("host").to_owned();
    app.overlay = crate::app::Overlay::ConnectionsView;
    let mut form = forward_form::new_form(&id, "db");
    for field in &mut form.fields {
        match field.key.as_str() {
            "listen_port" => field.text = "6379".into(),
            "target_port" => field.text = "6379".into(),
            _ => {}
        }
    }
    // As New Forward on the page opens it: over the view, which is kept under it.
    ask_form(&mut app, form.clone());
    assert!(app.overlay != crate::app::Overlay::ConnectionsView);
    app.forward_form_run(form);
    assert!(app.form.is_none(), "the form is done: {:?}", app.form);
    assert!(app.overlay == crate::app::Overlay::ConnectionsView);
    let rules = app.call("forward.rule_list", json!({"host_id": id}));
    let rules = rules.as_array().expect("rules");
    assert!(
        rules
            .iter()
            .any(|r| r["listen_port"] == 6379 && r["state"] == "closed"),
        "{rules:?}"
    );
}
