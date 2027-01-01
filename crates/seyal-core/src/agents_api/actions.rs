//! Dispatch for the agent action namespace.

use super::*;
use regex::Regex;

impl Runtime {
    pub(crate) fn agent_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "agent.start" => self.start_agent_pty(p, None, None, false),
            "agent.list" => {
                let page: crate::paging::Page = params(p.clone())?;
                let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
                names.sort();
                let mut places_cache = crate::agents::places::PlacesRequestCache::new();
                let mut rows = names
                    .iter()
                    .filter_map(|name| {
                        self.agent_json_for_list_with_current_dir(name, None)
                            .ok()
                            .map(|(mut view, current_dir)| {
                                let places = self.scoped_agent_places_cached_at(
                                    view["agent"].as_str().unwrap_or(name),
                                    view["session"].as_str().unwrap_or(""),
                                    &mut places_cache,
                                    current_dir.as_deref(),
                                );
                                Self::set_scoped_agent_list_places(&mut view, places);
                                view
                            })
                    })
                    .collect::<Vec<_>>();
                let current_sessions: std::collections::HashMap<String, String> = self
                    .agents
                    .locked()
                    .iter()
                    .map(|(name, agent)| (name.clone(), agent.session.clone()))
                    .collect();
                if !places_cache.validate_and_commit(self) {
                    for view in &mut rows {
                        Self::set_scoped_agent_list_places(
                            view,
                            crate::agents::places::Places::default().view(),
                        );
                    }
                }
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
                crate::paging::listing(rows, page)
            }
            "agent.get" => {
                let a: One = params(p)?;
                let mut v = self.agent_json(&a.agent, true, None)?;
                self.add_agent_state_projection(&mut v);
                self.guard_screen_text(&a.agent, &mut v);
                Ok(v)
            }
            "agent.report" => self.apply_agent_report(p, None),
            "agent.prompt" => {
                self.prompt_session(p, None, false, Self::grant_token().as_deref(), None, None)
            }
            "agent.wait" => self.agent_wait(p),
            "agent.interrupt" => {
                // Escape is what coding agents treat as "stop the current turn"; hard=true sends Ctrl-C.
                let a: Interrupt = params(p)?;
                let sid = self.agent_state(&a.agent, None)?.session;
                self.interrupt_session(&sid, a.hard)?;
                Ok(Value::Null)
            }
            "agent.close" => {
                let a: One = params(p)?;
                let sid = self.x_session(&a.agent)?;
                let (ag, report) = self.finish_agent(&a.agent, &sid, "closed")?;
                let persistence_debt = report["persistence_debt"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                match ag.pane {
                    Some(p) => {
                        self.call_implied("pane.terminate", json!({"pane": p, "confirm": true}))?;
                    }
                    None => self.end_session(&ag.session),
                }
                if !persistence_debt.is_empty() {
                    return Err(err(
                        "persistence_unavailable",
                        format!(
                            "closed agent, but task receipts remain unsettled: {}",
                            persistence_debt.join(", ")
                        ),
                    ));
                }
                Ok(Value::Null)
            }
            "agent.read_reply" => {
                #[derive(Deserialize)]
                struct ReadReply {
                    agent: String,
                    #[serde(default)]
                    max_lines: u64,
                    #[serde(default)]
                    unwrap: bool,
                }
                let a: ReadReply = params(p)?;
                let max_lines = if a.max_lines == 0 {
                    500
                } else {
                    a.max_lines.min(1000)
                };

                // Read agent output from scrollback
                let read_result = self.call(
                    "agent.read",
                    json!({
                        "agent": a.agent,
                        "scope": "history",
                        "unwrap": a.unwrap,
                        "lines": max_lines
                    }),
                );

                match read_result {
                    Ok(resp) => {
                        let text = resp.get("text").and_then(|t| t.as_str()).unwrap_or("");

                        // Find the last reply (after the last prompt marker)
                        let lines: Vec<&str> = text.lines().collect();
                        let mut reply_start = 0;

                        // Look backwards for prompt markers
                        for (i, line) in lines.iter().enumerate().rev() {
                            if line.trim().is_empty() {
                                continue;
                            }
                            // Common shell prompts
                            if line.ends_with("> ") || line.ends_with("$ ") || line.ends_with("# ")
                            {
                                reply_start = i + 1;
                                break;
                            }
                        }

                        let reply_text = lines[reply_start..].join("\n");
                        let reply_len = reply_text.len();

                        // What the agent itself said about its turn (a hook or report message),
                        // bounded; the text below is only what the screen showed.
                        let reported = self
                            .call("agent.get", json!({"agent": a.agent}))
                            .ok()
                            .and_then(|v| v["reported_message"].as_str().map(str::to_owned))
                            .map(|m| m.chars().take(1000).collect::<String>());
                        let text = if reply_len > 10000 {
                            // Cut on a character boundary: a byte index inside one would panic.
                            let cut = (0..=10000)
                                .rev()
                                .find(|i| reply_text.is_char_boundary(*i))
                                .unwrap_or(0);
                            format!("{}...[truncated]", &reply_text[..cut])
                        } else {
                            reply_text
                        };
                        Ok(json!({
                            "text": text,
                            "source": "screen",
                            "reported_message": reported,
                            "lines": lines[reply_start..].len(),
                            "truncated": reply_len > 10000
                        }))
                    }
                    Err(e) => Err(e),
                }
            }
            "agent.wait_regex" => {
                #[derive(Deserialize)]
                struct WaitRegex {
                    agent: String,
                    pattern: String,
                    #[serde(default)]
                    timeout_ms: u64,
                }
                let a: WaitRegex = params(p)?;
                // Validate pattern size (max 1 KB to prevent catastrophic backtracking)
                if a.pattern.len() > 1024 {
                    return Err(err("invalid_params", "pattern too large (max 1 KB)"));
                }
                // Compile regex
                let regex = Regex::new(&a.pattern)
                    .map_err(|e| err("invalid_params", format!("regex error: {e}")))?;

                // At most the contract's wait cap (it has no registry entry: only an embedded
                // caller reaches it, but no wait is unbounded).
                let timeout_ms =
                    crate::pool::wait_ms((a.timeout_ms != 0).then_some(a.timeout_ms), 5000);
                let end = Instant::now() + Duration::from_millis(timeout_ms);
                let pattern_copy = a.pattern.clone();

                loop {
                    // Read agent output
                    let read_result = self.call(
                        "agent.read",
                        json!({
                            "agent": a.agent,
                            "scope": "visible",
                            "unwrap": true,
                            "lines": 100
                        }),
                    );

                    if let Ok(read_resp) = read_result
                        && let Some(text) = read_resp.get("text").and_then(|t| t.as_str())
                        && regex.is_match(text)
                    {
                        return Ok(json!({
                            "matched": true,
                            "pattern": pattern_copy,
                            "text_sample": text.chars().take(200).collect::<String>()
                        }));
                    }

                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Ok(json!({
                            "matched": false,
                            "pattern": pattern_copy,
                            "timed_out": true
                        }));
                    }
                    std::thread::sleep(left.min(Duration::from_millis(100)));
                }
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
