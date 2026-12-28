//! What the pages ask for that changes something: opening and closing forwards, and the sign-in
//! one needs first. Each is asked once until answered.

use super::*;

/// A `host.connect` answered: for the host it was launched for, and only when nothing newer was
/// launched for that host since. The reply itself names no host; what went with the launch does.
pub(super) fn connected(app: &mut App, value: &Value) {
    let asked = crate::app::cx::requests::asked(value);
    let hosts: Vec<String> = {
        let mut state = app.cx.pages.0.borrow_mut();
        match asked["host"].as_str() {
            Some(host) => {
                if state.attempts.get(host).copied() != asked["n"].as_u64() {
                    return;
                }
                state.attempts.remove(host);
                vec![host.to_owned()]
            }
            // Only a test's hand-made reply has no tag: it stands for whatever is waiting.
            None if cfg!(test) => state.pending.iter().map(|(h, _)| h.clone()).collect(),
            None => Vec::new(),
        }
    };
    let pending = {
        let mut state = app.cx.pages.0.borrow_mut();
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending)
            .into_iter()
            .partition(|(h, _)| hosts.contains(h));
        state.pending = others;
        mine
    };
    for host in &hosts {
        app.conn.connecting.remove(host);
        release(app, "host.connect", host);
    }
    changed(app);
    if value.get("error").is_some() || pending.is_empty() {
        return;
    }
    let data = current(app);
    for (host, rule) in pending {
        let up = data.hosts.iter().any(|h| h.id == host && h.connected);
        let open = data.forwards.iter().any(|(id, rows)| {
            *id == host
                && rows.iter().any(|r| {
                    r.rule_id.as_deref() == Some(rule.as_str()) && r.state == forwards::State::Open
                })
        });
        if !up {
            let mut state = app.cx.pages.0.borrow_mut();
            let wait = state.waiting.entry(host).or_insert_with(|| Wait {
                rules: Vec::new(),
                reads: 0,
                next: Instant::now() + wait::WAIT_EVERY,
                asked: None,
            });
            wait.rules.push(rule);
        } else if !open {
            open_forward(app, &host, &rule);
        }
    }
}

/// Opens a saved rule, signing in to its host first when it is not connected. The press is the
/// person asking again, so a host whose sign-in failed is tried again (`force`; it trusts
/// nothing).
pub(in super::super) fn turn_on(app: &mut App, host: &str, rule: &str) {
    if !crate::app::cx::panel::settle(app, host) {
        return;
    }
    if current(app)
        .hosts
        .iter()
        .any(|h| h.id == host && h.connected)
    {
        open_forward(app, host, rule);
    } else {
        {
            let mut state = app.cx.pages.0.borrow_mut();
            state.pending.retain(|(h, r)| h != host || r != rule);
            state.pending.push((host.to_owned(), rule.to_owned()));
            // This press is this rule's request now; the others' stand.
            if let Some(wait) = state.waiting.get_mut(host) {
                wait.rules.retain(|r| r != rule);
                if wait.rules.is_empty() {
                    state.waiting.remove(host);
                }
            }
        }
        let failed = current(app).hosts.iter().any(|h| h.id == host && h.failed);
        let params = if failed {
            json!({"host_id": host, "force": true})
        } else {
            json!({"host_id": host})
        };
        let n = crate::app::cx::requests::next();
        let mut asked = crate::app::cx::requests::tag("connect", n);
        asked["host"] = json!(host);
        // A sign-in that is out serves this rule too.
        if let Some(asked) = app.cx.once.begin("host.connect", host, asked) {
            app.conn.connecting.insert(host.to_owned());
            app.cx
                .pages
                .0
                .borrow_mut()
                .attempts
                .insert(host.to_owned(), n);
            launch_asked(app, "host.connect", params, asked);
        }
    }
    app.force_dirty = true;
}

/// `action` on `target` may be asked again: it was answered, or cancelled.
pub(super) fn release(app: &mut App, action: &str, target: &str) {
    app.cx
        .once
        .end(&json!({"once": format!("{action} {target}")}));
}

/// Asks for `action` on `target` unless that is out already.
pub(super) fn launch_once(app: &mut App, action: &str, target: &str, params: Value) {
    if let Some(asked) = app.cx.once.begin(action, target, Value::Null) {
        launch_asked(app, action, params, asked);
    }
}

pub(super) fn open_forward(app: &mut App, host: &str, rule: &str) {
    // A rule's id is its host's own.
    let target = format!("{host} {rule}");
    let params = json!({"host_id": host, "rule_id": rule});
    launch_once(app, "forward.open", &target, params);
}

/// Closes the forward `id`: the same target as its switch opens.
pub(super) fn close_forward(app: &mut App, id: &str) {
    let of = current(app).forwards.iter().find_map(|(host, rows)| {
        let row = rows.iter().find(|r| r.forward_id.as_deref() == Some(id))?;
        Some(format!("{host} {}", row.rule_id.as_deref()?))
    });
    let target = of.unwrap_or_else(|| id.to_owned());
    launch_once(app, "forward.close", &target, json!({"forward_id": id}));
}
