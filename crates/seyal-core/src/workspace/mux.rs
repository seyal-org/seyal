//! Resize authority (MUX-025), session search (MUX-016) and remote-host staleness (MUX-027).

use crate::sync::LockExt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

const MAX_RESULTS: usize = 100;

/// A host is stale when never seen, or not seen for `stale_secs`.
pub(crate) fn is_stale(last_seen: Option<u64>, now: u64, stale_secs: u64) -> bool {
    last_seen.is_none_or(|t| now.saturating_sub(t) >= stale_secs)
}

impl Runtime {
    /// Records that a remote host answered just now.
    pub(crate) fn touch_host(&self, id: &str) {
        self.st
            .host_seen
            .locked()
            .insert(id.into(), crate::security::token::now());
    }

    pub(crate) fn host_freshness(&self, id: &str) -> Value {
        let seen = self.st.host_seen.locked().get(id).copied();
        let limit = self
            .settings
            .locked()
            .get("remote.stale_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(60);
        let now = crate::security::token::now();
        json!({"last_seen": seen, "age_secs": seen.map(|t| now.saturating_sub(t)),
            "stale": is_stale(seen, now, limit), "stale_after_secs": limit})
    }

    /// `session.resize` with one owner per session: the first client to name itself owns it.
    pub(crate) fn resize_with_authority(self: &Arc<Self>, mut p: Value) -> CallResult {
        // The client that asked: named in the call, else the connection's own identity.
        let client = p
            .as_object_mut()
            .and_then(|o| o.remove("client"))
            .and_then(|v| v.as_str().map(String::from))
            .or_else(|| {
                crate::runtime::state::current_ctx()
                    .and_then(|c| c["client"].as_str().map(String::from))
            });
        let id = p["session"].as_str().unwrap_or("").to_string();
        let sessions = self.sessions.locked();
        if !sessions.contains_key(&id) {
            return Err(err("not_found", format!("no session {id}")));
        }
        {
            let mut meta = self.st.meta.locked();
            let md = meta.entry(id.clone()).or_default();
            match (&md.resize_owner, &client) {
                (Some(owner), Some(c)) if owner == c => {}
                (Some(owner), _) => {
                    return Err(err(
                        "resize_denied",
                        format!(
                            "{id} is sized by {owner}; use session.resize_owner with takeover:true to take over"
                        ),
                    ));
                }
                (None, Some(c)) => md.resize_owner = Some(c.clone()),
                (None, None) => {}
            }
        }
        drop(sessions);
        self.call_core("session.resize", p)
    }

    /// A live assignment is never copied into a pane. Resolve it only for a local
    /// person's explicit read/search, after the caller has checked for a manual pin.
    pub(crate) fn pane_assignment(&self, pane: &str, session: &str) -> Option<(String, String)> {
        use crate::access;
        if !access::acts_for_person(&access::current())
            || access::ambient().is_some_and(|a| !access::acts_for_person(&a))
            || !access::objective_allowed("pane.objective.get", pane)
            || self.pack_state("teamwork") != crate::packs::PackState::On
        {
            return None;
        }
        let (id, label) = {
            let registry = self.agents.locked();
            let ag = registry
                .values()
                .find(|a| a.session == session && a.pane.as_deref() == Some(pane))?;
            if self.x_per_of(&ag.name, session, |p| p.private) != Some(false) {
                return None;
            }
            self.packs.assigned_objective(self, ag)?
        };
        let label = self.scrub_text(&label);
        (!label.is_empty()).then_some((id, label))
    }

    pub(crate) fn mux_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "session.resize_owner" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    client: Option<String>,
                    #[serde(default)]
                    takeover: bool,
                    expected_owner: Option<String>,
                }
                let mut a: A = params(p)?;
                let sessions = self.sessions.locked();
                if !sessions.contains_key(&a.session) {
                    return Err(err("not_found", format!("no session {}", a.session)));
                }
                if a.client.is_none() {
                    a.client = crate::runtime::state::current_ctx()
                        .and_then(|c| c["client"].as_str().map(String::from));
                }
                let (previous, owner) = {
                    let mut meta = self.st.meta.locked();
                    let md = meta.entry(a.session.clone()).or_default();
                    let previous = md.resize_owner.clone();
                    if a.expected_owner
                        .as_ref()
                        .is_some_and(|owner| previous.as_ref() != Some(owner))
                    {
                        return Err(err("resize_denied", "the resize owner changed"));
                    }
                    if let Some(c) = &a.client {
                        if c.is_empty() || c.len() > 64 {
                            return Err(err("invalid_params", "client must be 1..64 characters"));
                        }
                        if previous.as_ref().is_some_and(|o| o != c) && !a.takeover {
                            return Err(err(
                                "resize_denied",
                                format!(
                                    "owned by {}; pass takeover:true",
                                    previous.unwrap_or_default()
                                ),
                            ));
                        }
                        md.resize_owner = Some(c.clone());
                    }
                    (previous, md.resize_owner.clone())
                };
                drop(sessions);
                if owner != previous {
                    self.emit(
                        "session.resize_owner",
                        json!({"session": a.session, "owner": owner, "previous": previous}),
                    );
                }
                Ok(json!({"session": a.session, "owner": owner, "previous": previous}))
            }
            "session.search" => {
                #[derive(Deserialize)]
                struct A {
                    query: String,
                    limit: Option<usize>,
                    /// Omit terminal snapshots so callers can search retained pane metadata
                    /// without reading output that may contain unrelated private text.
                    metadata_only: Option<bool>,
                }
                let a: A = params(p)?;
                let q = a.query.trim().to_lowercase();
                if q.is_empty() || q.len() > 128 {
                    return Err(err("invalid_params", "query must be 1..128 characters"));
                }
                let limit = a.limit.unwrap_or(25).clamp(1, MAX_RESULTS);
                let metadata_only = a.metadata_only.unwrap_or(false);
                let personal = crate::access::acts_for_person(&crate::access::current());
                let hit = |s: &str| s.to_lowercase().contains(&q);
                let sessions = self.sessions.locked();
                let live_sessions = sessions.clone();
                let meta = self.st.meta.locked().clone();
                let mut out: Vec<Value> = vec![];
                let model = self.model.locked().clone();
                let live: std::collections::HashSet<String> = sessions.keys().cloned().collect();
                drop(sessions);
                let mut seen_sessions = std::collections::HashSet::new();
                for w in &model.workspaces {
                    for t in &w.tabs {
                        let mut panes: Vec<String> = Vec::new();
                        if let Some(root) = &t.root {
                            root.panes(&mut panes);
                        }
                        if hit(&t.name) || hit(&t.id) {
                            out.push(json!({"kind": "tab", "tab": t.id, "name": t.name, "workspace": w.id, "workspace_name": w.name}));
                        }
                        for pid in panes {
                            let Some(pane) = model.panes.iter().find(|p| p.id == pid) else {
                                continue;
                            };
                            let name = model.session_names.get(&pane.session);
                            let title = pane.title_override.as_deref().unwrap_or(&pane.title);
                            // What is on the pane now and where its shell says it is.
                            let (preview, cwd) = (!metadata_only)
                                .then(|| {
                                    live_sessions
                                        .get(&pane.session)
                                        .cloned()
                                        .map(|s| {
                                            let screen = s.snapshot().screen;
                                            let lines: Vec<String> = screen
                                                .rows
                                                .iter()
                                                .map(|r| {
                                                    r.iter()
                                                        .map(|c| {
                                                            if c.text.is_empty() {
                                                                " "
                                                            } else {
                                                                c.text.as_str()
                                                            }
                                                        })
                                                        .collect::<String>()
                                                        .trim_end()
                                                        .to_string()
                                                })
                                                .filter(|l| !l.is_empty())
                                                .collect();
                                            let tail = lines
                                                .iter()
                                                .rev()
                                                .take(3)
                                                .rev()
                                                .cloned()
                                                .collect::<Vec<_>>()
                                                .join(" | ");
                                            (
                                                tail.chars()
                                                    .map(|c| if c.is_control() { ' ' } else { c })
                                                    .take(160)
                                                    .collect::<String>(),
                                                screen.cwd.clone(),
                                            )
                                        })
                                        .unwrap_or_default()
                                })
                                .unwrap_or_default();
                            // Where it runs; "unknown" when that is not known, never "local" (#431).
                            let host = meta.get(&pane.session).map_or_else(
                                || "unknown".to_owned(),
                                |m| match (&m.host, m.endpoint_unknown) {
                                    (_, true) => "unknown".to_owned(),
                                    (Some(h), false) => h.clone(),
                                    (None, false) => "local".to_owned(),
                                },
                            );
                            // Gate before matching, so the response count cannot disclose a private note.
                            let pinned = pane.objective.as_deref().filter(|_| personal);
                            let assignment =
                                (personal && pinned.is_none() && live.contains(&pane.session))
                                    .then(|| self.pane_assignment(&pane.id, &pane.session))
                                    .flatten();
                            let objective = pinned
                                .map(|t| self.scrub_text(t))
                                .or_else(|| assignment.as_ref().map(|(_, text)| text.clone()));
                            let matched = objective.as_deref().filter(|text| hit(text));
                            let fields = [
                                pane.id.as_str(),
                                pane.session.as_str(),
                                title,
                                objective.as_deref().unwrap_or(""),
                                name.map_or("", |s| s.as_str()),
                                w.name.as_str(),
                                t.name.as_str(),
                                preview.as_str(),
                                cwd.as_deref().unwrap_or(""),
                            ];
                            if fields.iter().any(|f| hit(f)) {
                                seen_sessions.insert(pane.session.clone());
                                let mut row = json!({"kind": "pane", "pane": pane.id, "session": pane.session,
                                    "title": title, "name": name, "tab": t.id, "tab_name": t.name,
                                    "workspace": w.id, "workspace_name": w.name, "live": live.contains(&pane.session),
                                    "note": pane.note, "preview": preview, "cwd": cwd,
                                    "objective_match": matched.map(objective_snippet),
                                    "objective_source": matched.map(|_|if assignment.is_some() { "assignment" } else { "manual" }),
                                    "objective_historical": assignment.is_none() && (!live.contains(&pane.session)
                                        || meta.get(&pane.session).is_some_and(|m| m.origin == Some("restored"))),
                                    "host": host});
                                if metadata_only {
                                    if let Some(fields) = row.as_object_mut() {
                                        fields.remove("preview");
                                        fields.remove("cwd");
                                        fields.remove("note");
                                    }
                                }
                                out.push(row);
                            }
                        }
                    }
                }
                for (id, name) in &model.session_names {
                    if !seen_sessions.contains(id) && (hit(id) || hit(name)) {
                        out.push(json!({"kind": "session", "session": id, "name": name, "live": live.contains(id)}));
                        seen_sessions.insert(id.clone());
                    }
                }
                for id in &live {
                    if !seen_sessions.contains(id) && hit(id) {
                        out.push(json!({"kind": "session", "session": id, "name": Value::Null, "live": true}));
                    }
                }
                for ag in self.agents.locked().values() {
                    if hit(&ag.name) || hit(&ag.kind) || ag.role.as_deref().is_some_and(&hit) {
                        out.push(json!({"kind": "agent", "agent": ag.name, "agent_kind": ag.kind, "role": ag.role,
                            "session": ag.session, "pane": ag.pane}));
                    }
                }
                // Hosts with their connection state, so one picker covers local and remote.
                if let Ok(hosts) = self.call("host.list", json!({})) {
                    for h in hosts.as_array().into_iter().flatten() {
                        let text = |k: &str| h[k].as_str().unwrap_or("");
                        if hit(text("label")) || hit(text("host")) || hit(text("host_id")) {
                            out.push(json!({"kind": "host", "host_id": h["host_id"], "label": h["label"], "host": h["host"],
                                "state": h["state"], "stale": h["stale"], "last_seen": h["last_seen"], "error": h["error"]}));
                        }
                    }
                }
                let total = out.len();
                out.truncate(limit);
                Ok(
                    json!({"query": a.query, "results": out, "total": total, "truncated": total > limit}),
                )
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

/// A short, inert display excerpt for Jump. Full objective text is available only through the
/// explicitly targeted pane.objective.get action.
fn objective_snippet(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(96)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::is_stale;

    #[test]
    fn a_resize_takeover_cannot_replace_a_new_owner() {
        use super::*;
        let rt = Runtime::new();
        let session = rt
            .call("session.create", json!({"argv":["/bin/cat"]}))
            .unwrap();
        let sid = &session["session"];
        rt.call(
            "session.resize_owner",
            json!({"session":sid,"client":"window-incumbent"}),
        )
        .unwrap();
        let stale = rt
            .call(
                "session.resize_owner",
                json!({
                    "session":sid,"client":"window-joining","takeover":true,"expected_owner":"agent"
                }),
            )
            .unwrap_err();
        assert_eq!(stale.code, "resize_denied");
        let current = rt.call("session.list", json!({})).unwrap();
        assert_eq!(current[0]["resize_owner"], "window-incumbent");
        assert_eq!(current[0]["guarded_resize_owner"], true);
    }

    #[test]
    fn staleness_needs_a_recent_sighting() {
        assert!(is_stale(None, 100, 60));
        assert!(!is_stale(Some(90), 100, 60));
        assert!(is_stale(Some(40), 100, 60));
    }

    #[test]
    fn pane_objective_is_targeted_retained_context_and_searchable() {
        use super::*;
        let rt = Runtime::new();
        let pane = rt.call("pane.new", json!({"argv":["/bin/cat"]})).unwrap()["pane"]
            .as_str()
            .unwrap()
            .to_owned();

        let text = "Review the parser contract before editing the wire format.";
        rt.call("pane.objective.set", json!({"pane":pane,"objective":text}))
            .unwrap();
        assert_eq!(
            rt.call("pane.objective.get", json!({"pane":pane})).unwrap()["objective"],
            text
        );
        let public_layout = rt.call("layout.get", json!({})).unwrap();
        assert!(
            public_layout["model"]["panes"][0]
                .get("objective")
                .is_none()
        );

        let results = rt
            .call("session.search", json!({"query":"wire format"}))
            .unwrap();
        let result = results["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == pane)
            .unwrap();
        assert_eq!(result["objective_match"], text);

        let metadata = rt
            .call(
                "session.search",
                json!({"query":"wire format", "metadata_only":true}),
            )
            .unwrap();
        let metadata_row = metadata["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == pane)
            .unwrap();
        assert_eq!(metadata_row["objective_match"], text);
        assert!(metadata_row.get("preview").is_none());
        assert!(metadata_row.get("cwd").is_none());
        assert!(metadata_row.get("note").is_none());

        rt.call("pane.objective.clear", json!({"pane":pane}))
            .unwrap();
        assert_eq!(
            rt.call("pane.objective.get", json!({"pane":pane})).unwrap()["objective"],
            Value::Null
        );
        let results = rt
            .call("session.search", json!({"query":"wire format"}))
            .unwrap();
        assert!(
            !results["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["pane"] == pane)
        );
    }

    #[test]
    fn pane_objective_rejects_oversize_and_terminal_control_text() {
        use super::*;
        let rt = Runtime::new();
        let pane = rt.call("pane.new", json!({"argv":["/bin/cat"]})).unwrap()["pane"].clone();
        let long = "x".repeat(crate::layout::MAX_OBJECTIVE + 1);
        assert_eq!(
            rt.call("pane.objective.set", json!({"pane":pane,"objective":long}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        assert_eq!(
            rt.call(
                "pane.objective.set",
                json!({"pane":pane,"objective":"safe\u{001b}[31mred"})
            )
            .unwrap_err()
            .code,
            "invalid_params"
        );
    }

    #[test]
    fn pane_objective_survives_cold_restore_as_historical_context() {
        use super::*;
        let path = crate::test_support::unique_dir("pane-objective").join("layout.json");
        let pane = {
            let rt = Runtime::with_state(Some(path.clone()));
            let pane = rt.call("pane.new", json!({})).unwrap()["pane"]
                .as_str()
                .unwrap()
                .to_owned();
            rt.call(
                "pane.objective.set",
                json!({"pane":pane,"objective":"Check the migration path."}),
            )
            .unwrap();
            rt.shutdown(std::time::Duration::from_secs(5));
            pane
        };
        let rt = Runtime::with_state(Some(path));
        let objective = rt.call("pane.objective.get", json!({"pane":pane})).unwrap();
        assert_eq!(objective["objective"], "Check the migration path.");
        assert_eq!(objective["historical"], true);
        rt.shutdown(std::time::Duration::from_secs(5));
    }
}
