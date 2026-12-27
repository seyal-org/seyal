//! Forward rules whose host's connect answered before the host showed as up: it is read again
//! a few times, and the rules are opened or dropped.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{App, changed, launch, launch_asked, panels};

/// The host is read again [`WAIT_READS`] times, then the rules are dropped: a forward never
/// opens on some later connect.
pub(super) struct Wait {
    pub(super) rules: Vec<String>,
    pub(super) reads: u8,
    pub(super) next: Instant,
    /// The read that is out, and when it is given up on.
    pub(super) asked: Option<(u64, Instant)>,
}

const WAIT_READS: u8 = 3;
pub(super) const WAIT_EVERY: Duration = Duration::from_millis(600);
/// How long a read that never answers holds its rules.
const WAIT_ANSWER: Duration = Duration::from_secs(10);

/// A read of a host a rule waits for answered.
pub(super) fn read_again(app: &mut App, value: &Value) {
    let asked = super::super::requests::asked(value);
    let Some(host) = asked["host"].as_str() else {
        return;
    };
    let why = value.get("error").map(|error| {
        format!(
            "The host could not be read: {}",
            panels::plain(error["message"].as_str().unwrap_or(""), 200)
        )
    });
    let up = value["state"] == "connected";
    let rules = {
        let mut state = app.cx.pages.0.borrow_mut();
        let Some(wait) = state.waiting.get_mut(host) else {
            return;
        };
        if wait
            .asked
            .is_none_or(|(n, _)| Some(n) != asked["n"].as_u64())
        {
            return;
        }
        wait.asked = None;
        if !up && wait.reads < WAIT_READS {
            // From the answer, not the ask: a slow read is not read over.
            wait.next = Instant::now() + WAIT_EVERY;
            return;
        }
        state.waiting.remove(host).map(|wait| wait.rules)
    };
    changed(app);
    for rule in rules.unwrap_or_default() {
        if up {
            launch(
                app,
                "forward.open",
                json!({"host_id": host, "rule_id": rule}),
            );
        } else {
            not_turned_on(app, why.as_deref());
        }
    }
}

/// A rule asked for belongs to that connection: a disconnect drops it and says so, so that it
/// never opens on a later one.
pub(super) fn connection_ended(app: &mut App, event: &Value) {
    let data = &event["data"];
    let (Some("host.state"), Some(host)) = (event["kind"].as_str(), data["host_id"].as_str())
    else {
        return;
    };
    let state = data["state"].as_str().unwrap_or("");
    let dropped = {
        let mut pages = app.cx.pages.0.borrow_mut();
        let waited = matches!(state, "disconnected" | "failed" | "auth_failed")
            && pages.waiting.remove(host).is_some();
        let pending = pages.pending.len();
        // While the connect is out its own reply says how it failed, and a cancelled attempt's
        // event is not about a press made since.
        if state == "disconnected" && data["cancelled"] != true {
            pages.pending.retain(|(h, _)| h != host);
        }
        waited || pages.pending.len() != pending
    };
    if dropped {
        not_turned_on(app, Some("The host was disconnected."));
    }
}

fn not_turned_on(app: &mut App, why: Option<&str>) {
    app.failed(
        "The forward was not turned on",
        why.unwrap_or("The host did not show as connected."),
    );
}

/// Reads what is due, and gives up what has waited long enough; returns when to look next.
pub(super) fn tick(app: &mut App, now: Instant) -> Option<Instant> {
    let mut reads = Vec::new();
    let mut given_up = 0;
    {
        let mut state = app.cx.pages.0.borrow_mut();
        state.waiting.retain(|host, wait| {
            if let Some((_, gives_up)) = wait.asked {
                if gives_up > now {
                    return true;
                }
                given_up += wait.rules.len();
                return false;
            }
            if wait.next > now {
                return true;
            }
            let n = super::super::requests::next();
            (wait.reads, wait.asked) = (wait.reads + 1, Some((n, now + WAIT_ANSWER)));
            reads.push((host.clone(), n));
            true
        });
    }
    for (host, n) in reads {
        let mut asked = super::super::requests::tag("forward-wait", n);
        asked["host"] = json!(host);
        launch_asked(app, "host.status", json!({"host_id": host}), asked);
    }
    for _ in 0..given_up {
        not_turned_on(app, None);
    }
    app.cx
        .pages
        .0
        .borrow()
        .waiting
        .values()
        .map(|w| w.asked.map_or(w.next, |(_, gives_up)| gives_up))
        .min()
}
