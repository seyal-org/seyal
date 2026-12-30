//! The named-entry layout. The installer manages one whole top-level value per agent and channel.

use serde_json::{Map, Value, json};

use super::{HookOwnership, HookProfile, MARK, OwnedGroup, configured_command, group_fingerprint};
use crate::{proto::ErrorBody, runtime::err};

pub(super) fn merge(
    doc: &Value,
    agent: &str,
    profile: &HookProfile,
    install: bool,
    post_tool: bool,
    ownership: &mut HookOwnership,
) -> Result<(Value, Vec<Value>), ErrorBody> {
    let mut doc = doc.clone();
    let root = doc
        .as_object_mut()
        .ok_or_else(|| err("refused", "settings must be a JSON object"))?;
    let name = format!("{}-{agent}", seyal_client::channel::DIR);
    let record_event = format!("@named:{name}");
    let ours =
        |record: &OwnedGroup| record.event == record_event && record.kind.as_deref() == Some(agent);
    let current = root.get(&name);
    if let Some(current) = current {
        let fingerprint = group_fingerprint(current);
        if !ownership
            .groups
            .iter()
            .any(|r| ours(r) && r.fingerprint == fingerprint)
        {
            return Err(err(
                "refused",
                format!("hook entry {name} is unrecorded or edited; the settings were not touched"),
            ));
        }
    }
    let events: Map<String, Value> = profile
        .events
        .iter()
        .filter(|event| install && (post_tool || !profile.opt_in(&event.event)))
        .map(|event| {
            let report = configured_command(agent, &event.event, &event.report, profile);
            let command = format!(
                "{}; printf '%s\\n' '{{}}' {MARK}",
                report.strip_suffix(MARK).unwrap_or(&report).trim_end()
            );
            let handler = json!({"type":"command", "command":command, "timeout":2});
            let set = if profile.matcher_events.contains(&event.event) {
                json!([{"matcher":".*","hooks":[handler]}])
            } else {
                json!([handler])
            };
            (event.event.clone(), set)
        })
        .collect();
    let wanted = (!events.is_empty()).then_some(Value::Object(events));
    if current == wanted.as_ref() {
        if current.is_none() {
            ownership.retain(|r| !ours(r));
        }
        return Ok((doc, vec![]));
    }
    let action = if wanted.is_none() {
        "removed"
    } else if current.is_some() {
        "updated"
    } else {
        "added"
    };
    ownership.retain(|r| !ours(r));
    if let Some(entry) = wanted {
        ownership.groups.push(OwnedGroup {
            event: record_event,
            command: name.clone(),
            fingerprint: group_fingerprint(&entry),
            created_event: false,
            created_hooks: false,
            kind: Some(agent.to_owned()),
            notify_snapshot: None,
        });
        ownership.changed = true;
        root.insert(name.clone(), entry);
    } else {
        root.remove(&name);
    }
    Ok((doc, vec![json!({"entry":name,"action":action})]))
}
