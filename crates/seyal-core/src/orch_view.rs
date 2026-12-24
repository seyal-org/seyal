//! What a pane token sees when it lists: itself and the sessions, panes and agents it started.
//!
//! The listing actions are not tied to one target, so the ordinary gate denies them to a
//! connection limited to one pane. A pane token that holds `read` may call them, and the answer
//! is cut down to the pane's own spawn tree (its descendants by parent lineage, never siblings,
//! ancestors or unrelated panes). The tree decides, the same rule as every other lineage read.

use serde_json::{Value, json};

use crate::{access::Caller, proto::ErrorBody, runtime::Runtime};

/// The listing actions a pane token may call, answered for its own spawn tree only.
pub(crate) const LISTINGS: &[&str] = &["agent.list", "session.list", "layout.get"];

impl Runtime {
    /// Whether `session` is the caller's own session or one it started.
    fn in_own_tree(&self, own: &str, session: &str) -> bool {
        own == session || self.pane_tree.locked().owns(own, session)
    }

    /// Whether `pane` is the caller's own pane or one it started: where it may place a new pane.
    pub(crate) fn anchor_in_tree(&self, own_pane: &str, own: &str, pane: Option<&str>) -> bool {
        let Some(pane) = pane else { return false };
        pane == own_pane
            || self
                .model
                .locked()
                .panes
                .iter()
                .find(|p| p.id == pane)
                .is_some_and(|p| self.pane_tree.locked().owns_pane(own, p))
    }

    /// The gate for a listing from a pane token: it needs `read`, and cannot name a saved host.
    pub(crate) fn listing_gate(
        &self,
        c: &Caller,
        method: &str,
        p: &Value,
    ) -> Option<Result<(), ErrorBody>> {
        if !LISTINGS.contains(&method) || !c.has("read") {
            return None;
        }
        if !p["host_id"].is_null() || !p["forward_id"].is_null() {
            return None;
        }
        Some(Ok(()))
    }

    /// Cuts the answer of a listing to what the ambient pane token may see. Other callers get
    /// the answer unchanged.
    pub(crate) fn scope_listing(
        &self,
        method: &str,
        answer: Value,
        page: Option<crate::paging::Page>,
    ) -> Result<Value, ErrorBody> {
        let caller = crate::access::current();
        let Some((pane, own)) = crate::access::spawn_source(&caller) else {
            return Ok(answer);
        };
        if !LISTINGS.contains(&method) {
            return Ok(answer);
        }
        let keep =
            |row: &Value, key: &str| row[key].as_str().is_some_and(|s| self.in_own_tree(own, s));
        match method {
            "layout.get" => Ok(self.own_layout(pane, own, &answer)),
            _ => {
                let rows: Vec<Value> = answer
                    .as_array()
                    .or_else(|| answer["items"].as_array())
                    .map(|r| r.iter().filter(|r| keep(r, "session")).cloned().collect())
                    .unwrap_or_default();
                crate::paging::listing(rows, page.unwrap_or_default())
            }
        }
    }

    /// For a pane token's `agent.list` or `session.list`: removes `offset` and `limit` from the
    /// request, so the full listing is cut first, and returns them to page the cut one.
    pub(crate) fn take_page_for_cut(
        &self,
        method: &str,
        mut p: Value,
    ) -> (Value, Option<crate::paging::Page>) {
        if !matches!(method, "agent.list" | "session.list")
            || crate::access::spawn_source(&crate::access::current()).is_none()
        {
            return (p, None);
        }
        let page = crate::paging::Page {
            offset: p["offset"].as_u64().map(|v| v as usize),
            limit: p["limit"].as_u64().map(|v| v as usize),
        };
        if let Some(o) = p.as_object_mut() {
            o.remove("offset");
            o.remove("limit");
        }
        (p, Some(page))
    }

    /// A layout view of the caller's own tab: the panes that are the caller's or its descendants,
    /// where they sit, and which session and agent each holds.
    fn own_layout(&self, pane: &str, own: &str, full: &Value) -> Value {
        let model = self.model.locked();
        let tab = model.tab_id_of_pane(pane);
        let panes: Vec<Value> = model
            .panes
            .iter()
            .filter(|p| self.in_own_tree(own, &p.session))
            .map(|p| {
                json!({
                    "pane": p.id,
                    "session": p.session,
                    "title": p.title,
                    "self": p.id == pane,
                    "tab": model.tab_id_of_pane(&p.id),
                })
            })
            .collect();
        let rects = tab
            .as_ref()
            .and_then(|t| full["rects"][t].as_array().cloned())
            .unwrap_or_default();
        json!({
            "scoped": "own pane and the panes it started",
            "pane": pane,
            "tab": tab,
            "panes": panes,
            "rects": {tab.clone().unwrap_or_default(): rects
                .into_iter()
                .filter(|r| panes.iter().any(|p| p["pane"] == r["pane"]))
                .collect::<Vec<_>>()},
            "revision": full["revision"],
        })
    }
}

/// Why a pane token's `pane.new` or `session.create` is refused for stating nothing: with no
/// program either would open the user's login shell (and `pane.new` would take focus), which no
/// tool in a pane should do by omission. Intent is a non-empty `argv` list; for `pane.new` also a
/// non-empty `text` (a command typed into the new shell). A title, `dir` or `tab` only places or
/// names the pane. `None` when the request says what it wants. `pane.split` is not held to this:
/// it names the pane it splits and the direction, so the request already says what it does.
pub(crate) fn explicit_intent(method: &str, p: &Value) -> Option<&'static str> {
    let argv = p["argv"].as_array().is_some_and(|a| !a.is_empty());
    let text = p["text"].as_str().is_some_and(|t| !t.trim().is_empty());
    match method {
        "pane.new" if !argv && !text => Some(
            "an empty request would open a login shell and take focus; name what to run with argv (a non-empty list) or text (a command to type); title, dir and tab only place the pane",
        ),
        "session.create" if !argv => Some(
            "an empty request would start a login shell; name what to run with argv (a non-empty list)",
        ),
        _ => None,
    }
}
