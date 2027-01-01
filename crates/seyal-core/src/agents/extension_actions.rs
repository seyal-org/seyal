//! Dispatch for the teamwork extension actions.

use super::*;

impl Runtime {
    pub(crate) fn ext_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        if m == "run.resume" {
            self.require_run_owner()?;
            return self.resume_acp(&json!({"run_id":p["run_id"],"agent":p["agent"]}));
        }
        if m == "run.takeover" {
            self.require_run_owner()?;
            return self.takeover_acp(&p);
        }
        if m.starts_with("run.") {
            return self.run_call(m, &p);
        }
        // Read-only enumeration on a saved host goes through the host bridge (the same scopes,
        // argv quoting and blocked-host rules as `host.api`); the answer is the remote's own.
        if matches!(m, "agent.list" | "agent.get")
            && let Some(h) = p["host_id"].as_str()
        {
            let mut inner = p.clone();
            if let Some(o) = inner.as_object_mut() {
                o.remove("host_id");
                o.remove("forward_id");
            }
            let bridge =
                json!({"host_id": h, "method": m, "params": inner, "forward_id": p["forward_id"]});
            // The caller needs the scope of the bridge, not just of a read.
            self.gate(&crate::access::current(), "host.api", &bridge)?;
            let mut r = self.call("host.api", bridge)?;
            if let Some(a) = r.as_array_mut() {
                for v in a {
                    v["host_id"] = json!(h);
                }
            } else if r.is_object() {
                r["host_id"] = json!(h);
                // A page: the agents are in `items`; each says which host it is from.
                if let Some(items) = r["items"].as_array_mut() {
                    for v in items {
                        v["host_id"] = json!(h);
                    }
                }
            }
            return Ok(r);
        }
        match m {
            "agent.screen_reply_challenge" => return self.x_screen_reply_challenge(p),
            "agent.start" => return self.ext_start(p),
            "agent.get" => {
                let name = p["agent"].as_str().unwrap_or("");
                let sid = self.x_session(name)?;
                if let Err(error) = self.poll_report(name, Some(&sid))
                    && !crate::agents::transient_state_error(&error)
                {
                    return Err(error);
                }
                let mut v = self.x_view(name)?;
                if v["session"].as_str() != Some(sid.as_str()) {
                    return Err(err("stale", "agent occupant changed while reading"));
                }
                if let Some(session) = v["session"].as_str() {
                    let places = self.scoped_agent_places(name, session);
                    v["home"] = places["home"].clone();
                    v["repos"] = places["repos"].clone();
                    v["repos_more"] = places["repos_more"].clone();
                }
                self.guard_screen_text(name, &mut v);
                return Ok(v);
            }
            "agent.list" => {
                self.poll_reports();
                let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
                names.sort();
                let mut places_cache = places::PlacesRequestCache::new();
                let mut result = json!(
                    names
                        .iter()
                        .filter_map(|n| self.x_view_for_list_with_current_dir(n).ok())
                        .map(|(mut v, current_dir)| {
                            let places = self.scoped_agent_places_cached_at(
                                v["agent"].as_str().unwrap_or_default(),
                                v["session"].as_str().unwrap_or_default(),
                                &mut places_cache,
                                current_dir.as_deref(),
                            );
                            Self::set_scoped_agent_list_places(&mut v, places);
                            if let Some(o) = v.as_object_mut() {
                                o.remove("text");
                                if o.get("driver").and_then(Value::as_str) == Some("acp") {
                                    o.remove("events");
                                    o.remove("reply");
                                }
                            }
                            v
                        })
                        .collect::<Vec<_>>()
                );
                let current_sessions: std::collections::HashMap<String, String> = self
                    .agents
                    .locked()
                    .iter()
                    .map(|(name, agent)| (name.clone(), agent.session.clone()))
                    .collect();
                if !places_cache.validate_and_commit(self)
                    && let Some(rows) = result.as_array_mut()
                {
                    for row in rows {
                        Self::set_scoped_agent_list_places(row, places::Places::default().view());
                    }
                }
                if let Some(rows) = result.as_array_mut() {
                    rows.retain(|view| {
                        view["agent"]
                            .as_str()
                            .zip(view["session"].as_str())
                            .is_some_and(|(name, session)| {
                                current_sessions
                                    .get(name)
                                    .is_some_and(|current| current == session)
                            })
                    });
                }
                return Ok(result);
            }
            "agent.wait" => return self.agent_call(m, p),
            // It may wait for the screen to settle first: the caller's grant is checked again when
            // the text is handed over.
            "agent.prompt" => {
                return self.ext_prompt(p, None, false, Self::grant_token().as_deref());
            }
            "agent.interrupt" => {
                let holder = p["holder"].as_str().map(String::from);
                if let Some(name) = p["agent"].as_str().filter(|a| self.is_acp(a)) {
                    return self.structured_cancel(name, &p, None, None, None);
                }
                self.x_guard(p["agent"].as_str().unwrap_or(""), holder.as_deref())?;
                return self.agent_call(m, p);
            }
            _ => {}
        }
        if let Some(r) = self.agent_lifecycle_call(m, &p) {
            return r;
        }
        if let Some(r) = self.handover_call(m, &p) {
            return r;
        }
        if let Some(r) = self.meta_call(m, &p) {
            return r;
        }
        if let Some(r) = self.route_call(m, &p) {
            return r;
        }
        if let Some(r) = self.ops_call(m, &p) {
            return r;
        }
        if let Some(r) = self.discover_call(m, &p) {
            return r;
        }
        if let Some(r) = self.task_call(m, &p) {
            return r;
        }
        if let Some(r) = self.orch_call(m, &p) {
            return r;
        }
        if let Some(r) = self.workflow_call(m, &p) {
            return r;
        }
        if let Some(r) = self.ship_call(m, &p) {
            return r;
        }
        Err(err("unknown_method", format!("no action {m}")))
    }
}
