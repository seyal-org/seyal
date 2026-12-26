//! The words of agent access on a saved host: the grants that name it, from `token.list` (a local
//! record), for the Agent Access page, a host's tab and the count beside it.

use serde_json::Value;

fn live(grant: &Value) -> bool {
    grant["active"].as_bool().unwrap_or(false) && !grant["revoked"].as_bool().unwrap_or(false)
}

fn names(grant: &Value, host_id: &str) -> bool {
    grant["hosts"]
        .as_array()
        .is_some_and(|hosts| hosts.iter().any(|h| h.as_str() == Some(host_id)))
}

/// How many active grants name `host_id`, from a `token.list` answer.
pub(super) fn count_for(list: &Value, host_id: &str) -> usize {
    list.as_array().map_or(0, |all| {
        all.iter().filter(|g| live(g) && names(g, host_id)).count()
    })
}

/// The live grants that name `host_id`, as `(token_id, label)`.
fn named(list: &Value, host_id: &str) -> Vec<(String, String)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|g| live(g) && names(g, host_id))
        .take(64)
        .filter_map(|g| {
            let token_id = super::panels::plain(g["token_id"].as_str()?, 64);
            let label = super::panels::plain(g["label"].as_str().unwrap_or(""), 64);
            let label = if label.is_empty() {
                "Agent grant".to_owned()
            } else {
                label
            };
            Some((token_id, label))
        })
        .collect()
}

// ---------------------------------------------------------------- the page's words

/// `48 min left`, from the expiry and the current time (both Unix seconds).
pub(super) fn left_words(expires: u64, now: u64) -> String {
    let left = expires.saturating_sub(now);
    match left {
        0 => "expired".to_owned(),
        1..=59 => "under a minute left".to_owned(),
        60..=3599 => format!("{} min left", left / 60),
        3600..=86_399 => format!("{} h left", left / 3600),
        86_400..=172_799 => "1 day left".to_owned(),
        _ => format!("{} days left", left / 86_400),
    }
}

fn may(grant: &Value, user: &str) -> String {
    let has = |family: &str| {
        grant["families"]
            .as_array()
            .is_none_or(|all| all.iter().any(|f| f.as_str() == Some(family)))
    };
    let run = if user.is_empty() {
        "run any command".to_owned()
    } else {
        format!("run any command as {user}")
    };
    let parts: Vec<String> = [
        ("exec", run),
        ("open_pane", "open panes".to_owned()),
        ("forward", "use forwards".to_owned()),
        ("copy", "copy files".to_owned()),
    ]
    .into_iter()
    .filter(|(family, _)| has(family))
    .map(|(_, words)| words)
    .collect();
    match parts.as_slice() {
        [] => "Can look at its connection only".to_owned(),
        [one] => format!("Can {one}"),
        [first, last] => format!("Can {first}, and {last}"),
        [rest @ .., last] => format!("Can {}, and {last}", rest.join(", ")),
    }
}

/// The grants that reach `host_id` as `(token_id, label, what it may do)`.
pub(super) fn access_rows(
    list: &Value,
    host_id: &str,
    user: &str,
    now: u64,
) -> Vec<(String, String, String)> {
    let all = list.as_array().map(Vec::as_slice).unwrap_or_default();
    named(list, host_id)
        .into_iter()
        .filter_map(|(token_id, label)| {
            let grant = all
                .iter()
                .find(|g| g["token_id"].as_str() == Some(token_id.as_str()))?;
            let mut detail = may(grant, user);
            if grant["protected"].as_bool().unwrap_or(false) {
                detail.push_str(" \u{b7} allowed on Protected");
            }
            if let Some(expires) = grant["expires"].as_u64() {
                detail.push_str(&format!(" \u{b7} {}", left_words(expires, now)));
            }
            Some((token_id, label, detail))
        })
        .collect()
}

#[cfg(test)]
#[path = "connections_agents_tests.rs"]
mod tests;
