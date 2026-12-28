//! Bounded, run-correlated path and push claims. These receipts are display evidence only;
//! they never create a checkout anchor or authorize filesystem access.
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::record::Source;
use crate::{platform::now_ms, runtime::Runtime, sync::LockExt};

const MAX_RECEIPT_TEXT: usize = 512;

fn safe_text(rt: &Runtime, value: &Value) -> Option<String> {
    let raw = value.as_str()?;
    if raw.is_empty() || raw.len() > 2048 || raw.chars().any(char::is_control) {
        return None;
    }
    let scrubbed = rt.scrub_text(raw);
    (scrubbed == raw).then(|| raw.chars().take(MAX_RECEIPT_TEXT).collect())
}

/// Resolve a relative hint under a Core-verified home using lexical components only. No stat,
/// canonicalization, or repository discovery occurs here.
fn display_path(home: &Value, raw: &str) -> Option<String> {
    let path = Path::new(raw);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(home["path"].as_str()?).join(path)
    };
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            Component::Normal(part) => out.push(part),
        }
    }
    let text = out.to_str()?;
    (text.len() <= 2048 && text.starts_with('/')).then(|| text.to_owned())
}

pub(super) fn append_hook(rt: &Runtime, id: &str, session: &str, event: &str, fields: &Value) {
    let snapshot = match rt.run_record(id) { Ok(row) => row, Err(_) => return };
    if snapshot.session != session || snapshot.disposition != super::record::Disposition::Live {
        return;
    }
    let mut paths = Vec::new();
    for (source, field) in [
        ("cwd", "cwd"),
        ("file", "file"),
        ("tool_input.path", "tool_input.path"),
    ] {
        if let Some(path) = fields
            .get(field)
            .and_then(|v| safe_text(rt, v))
            .and_then(|p| display_path(&snapshot.home, &p))
            && !paths.iter().any(|known: &Value| known["path"] == path)
        {
            paths.push(json!({"source":source,"path":path}));
        }
    }
    let tool = ["tool_name", "tool_use_id"].into_iter()
        .filter_map(|k| fields.get(k).and_then(|v| safe_text(rt, v)).map(|v| (k.to_owned(), json!(v))))
        .collect::<serde_json::Map<_, _>>();
    let data = json!({"session":session,"generation":snapshot.submission_generation,
        "event":event,"paths":paths,"tool":tool});
    rt.update_run(id, |row| {
        if row.session == session && row.submission_generation == snapshot.submission_generation {
            row.append(Source::Reported, "path_receipt", data);
        }
    });
    if let Some(generation) = snapshot.submission_generation {
        let claim = json!({
            "remote":fields["push_remote"],"branch":fields["push_branch"],
            "old":fields["push_old"],"new":fields["push_new"]
        });
        append_reported_push(rt, id, generation, &claim);
    }
}

pub(super) fn append_pane_hook(rt: &Runtime, pane: &str, kind: &str, event: &str, fields: &Value) {
    let session = rt.model.locked().panes.iter().find(|p| p.id == pane).map(|p| p.session.clone());
    let Some(session) = session else { return };
    if crate::access::ambient().and_then(|c| c.sessions).is_some_and(|s| !s.contains(&session)) {
        return;
    }
    let run = rt.agents.locked().values().find(|a| a.session == session && a.kind == kind)
        .map(|a| (a.run.id.clone(), a.session.clone()));
    if let Some((id, session)) = run {
        append_hook(rt, &id, &session, event, fields);
    }
}

pub(super) fn append_pane_path(rt: &Runtime, pane: &str, session: &str, source: &str, raw: &str) {
    let run = rt.agents.locked().values().find(|a| a.session == session && a.pane.as_deref() == Some(pane))
        .map(|a| a.run.id.clone());
    let Some(id) = run else { return };
    let snapshot = match rt.run_record(&id) { Ok(row) => row, Err(_) => return };
    if snapshot.session != session { return; }
    let Some(raw) = safe_text(rt, &Value::String(raw.to_owned())) else { return };
    let Some(path) = display_path(&snapshot.home, &raw) else { return };
    let generation = snapshot.submission_generation;
    rt.update_run(&id, |row| {
        if row.session == session && row.submission_generation == generation {
            row.append(Source::Reported, "path_receipt", json!({
                "session":session,"generation":generation,"source":source,"path":path
            }));
        }
    });
}

pub(super) fn append_observed_process_path(rt: &Runtime, id: &str, session: &str, pid: i32, raw: &str) {
    let snapshot = match rt.run_record(id) { Ok(row) => row, Err(_) => return };
    if snapshot.session != session || !Path::new(raw).is_absolute() { return; }
    let Some(raw) = safe_text(rt, &Value::String(raw.to_owned())) else { return };
    let Some(path) = display_path(&Value::Null, &raw) else { return };
    let generation = snapshot.submission_generation;
    rt.update_run(id, |row| {
        if row.session == session && row.submission_generation == generation {
            row.append(Source::Observed, "path_receipt", json!({
                "session":session,"generation":generation,"source":"descendant_process_cwd","pid":pid,"path":path
            }));
        }
    });
}

pub(super) fn append_acp_path(rt: &Runtime, id: &str, generation: u64, path: &Value) {
    let Some(path) = safe_text(rt, path) else { return };
    let snapshot = match rt.run_record(id) { Ok(row) => row, Err(_) => return };
    let Some(path) = display_path(&snapshot.home, &path) else { return };
    rt.update_run(id, |row| {
        if row.driver == "acp"
            && row.submission_generation == Some(generation)
            && !row.submission_settled
        {
            row.append(Source::Reported, "path_receipt", json!({
                "session":row.session,"generation":generation,"source":"acp_location","path":path
            }));
        }
    });
}

fn valid_name(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    (!s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b)))
        .then(|| s.to_owned())
}

impl Runtime {
    pub(crate) fn record_pane_hook_receipt(&self, pane: &str, kind: &str, event: &str, fields: &Value) {
        append_pane_hook(self, pane, kind, event, fields);
    }

    pub(crate) fn record_pane_reported_path(&self, pane: &str, session: &str, source: &str, path: &str) {
        append_pane_path(self, pane, session, source, path);
    }

    pub(crate) fn record_observed_process_path(&self, name: &str, session: &str, pid: i32, path: &str) {
        let id = self.agents.locked().get(name).filter(|a| a.session == session).map(|a| a.run.id.clone());
        if let Some(id) = id { append_observed_process_path(self, &id, session, pid, path); }
    }
}

/// Store an explicitly structured push claim. Remote URLs, command text and ambiguous claims
/// are deliberately not accepted; this remains reported evidence and does not pin refs.
pub(super) fn append_reported_push(rt: &Runtime, id: &str, generation: u64, claim: &Value) {
    let (Some(remote), Some(branch), Some(old), Some(new)) = (
        valid_name(&claim["remote"]), valid_name(&claim["branch"]),
        valid_name(&claim["old"]), valid_name(&claim["new"]),
    ) else { return };
    if old == new { return; }
    rt.update_run(id, |row| {
        if row.submission_generation == Some(generation) && !row.submission_settled {
            row.append(Source::Reported, "push_reported", json!({
                "generation":generation,"remote":remote,"branch":branch,"old":old,"new":new,
                "evidence":"explicit_tool_claim","pinned":false,"at_ms":now_ms()
            }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn relative_paths_are_only_joined_lexically_to_verified_home() {
        let home = json!({"path":"/verified/work"});
        assert_eq!(display_path(&home, "src/../lib.rs").as_deref(), Some("/verified/work/lib.rs"));
        assert_eq!(display_path(&home, "../../elsewhere/file").as_deref(), Some("/elsewhere/file"));
        assert_eq!(display_path(&Value::Null, "relative"), None);
    }

    #[test]
    fn push_names_reject_urls_and_unbounded_values() {
        assert_eq!(valid_name(&json!("origin")), Some("origin".into()));
        assert_eq!(valid_name(&json!("https://host/repo")), None);
        assert_eq!(valid_name(&json!("branch with spaces")), None);
    }
}
