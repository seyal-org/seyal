//! The `pane.report` a hook process sends for an event the daemon maps. One control frame carries
//! it whatever the payload held: the request is measured the way the sender's own check measures
//! it (envelope included). The fields the rules of the event read are kept first, wherever they
//! are in the payload; what does not fit is dropped, those fields last.

use serde_json::{Map, Value, json};

use super::HookProfile;

/// Smallest text a field is cut to while the request is still too large; below it the field goes.
const FLOOR: usize = 64;

/// Most field names taken from the daemon's answer. A valid profile names at most 577 for one
/// event (64 rules, each with a `when` field and up to 8 `failed` fields, and the transcript field).
const MAX_NEEDED: usize = 1024;

fn request(pane: &str, kind: &str, event: &str, fields: &Map<String, Value>) -> Value {
    json!({"pane": pane, "hook": {"kind": kind, "event": event, "fields": fields}})
}

fn fits(report: &Value) -> bool {
    seyal_protocol::frame::check_request("pane.report", report).is_ok()
}

/// The payload fields the rules of `event` read under `profile`, and the transcript path field:
/// what a report has to carry for the event to mean something.
pub fn fields_read(profile: &HookProfile, event: &str) -> Vec<String> {
    use super::HookOut::{Blocked, Failed, Idle, Working};
    let mut names: Vec<String> = profile.transcript_field.iter().cloned().collect();
    for rule in profile.rules.iter().filter(|r| r.event == event) {
        names.extend(rule.when.iter().map(|w| w.field.clone()));
        match &rule.out {
            Working => {}
            Blocked { detail, .. } => names.extend(detail.clone()),
            Failed { fields } => names.extend(fields.iter().cloned()),
            Idle { background, reply } => {
                names.extend(background.clone());
                names.extend(reply.clone());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names
}

/// Makes `value` smaller; `false` when nothing is left to take from it. A list keeps at least one
/// entry: one running task is what makes a stop background work.
fn shrink(value: &mut Value) -> bool {
    match value {
        Value::String(text) if text.len() > FLOOR => {
            let mut end = text.len() / 2;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            true
        }
        Value::Array(list) if list.len() > 1 => {
            list.truncate(list.len() / 2);
            true
        }
        _ => false,
    }
}

/// The report for a hook `event` of `kind` with the JSON `payload` the hook received, always
/// within one control frame. When the bounded fields (`bound_fields`) leave nothing out and fit,
/// they go as they are. Otherwise `needed` (asked for only then) names the fields the event's
/// rules read: they are taken from the whole payload, so the 32-field cap cannot drop one, and
/// kept first; a needed field that is itself too big is cut. The other bounded fields follow,
/// smallest first, while they fit. `None` when not even the event's name fits.
pub fn hook_report(
    pane: &str,
    kind: &str,
    event: &str,
    payload: &Value,
    needed: impl FnOnce() -> Vec<String>,
) -> Option<Value> {
    let (all, complete) = super::bounded(payload);
    if complete {
        let whole = request(pane, kind, event, &all);
        if fits(&whole) {
            return Some(whole);
        }
    }
    if !fits(&request(pane, kind, event, &Map::new())) {
        return None;
    }
    let mut needed = needed();
    needed.truncate(MAX_NEEDED);
    let mut kept = super::bound_named(payload, &needed);
    while !fits(&request(pane, kind, event, &kept)) {
        let largest = kept
            .iter()
            .max_by_key(|(_, v)| v.to_string().len())
            .map(|(k, _)| k.clone())?;
        if !shrink(&mut kept[&largest]) {
            kept.remove(&largest);
        }
    }
    let mut rest: Vec<(&String, &Value)> = all
        .iter()
        .filter(|(name, _)| !kept.contains_key(*name))
        .collect();
    rest.sort_by_key(|(name, v)| (v.to_string().len(), (*name).clone()));
    for (name, value) in rest {
        kept.insert(name.clone(), value.clone());
        if !fits(&request(pane, kind, event, &kept)) {
            kept.remove(name);
        }
    }
    Some(request(pane, kind, event, &kept))
}
