//! Raw keys, blocked-prompt handling, takeover, focus, cancellation and the detection manifest
//! (AGT-006, AGT-010, AGT-011, AGT-012, AGT-015/016/017, AGT-026).

use crate::sync::LockExt;
use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};

use super::{
    manifest::{ActiveMarker, Detection},
    req_str,
};
use crate::{
    agents_api::StateEvidence,
    engine::api::{Key, KeyPress, Mods},
    runtime::{CallResult, Runtime, err},
};

const MAX_KEYS: usize = 64;

pub(super) struct AnswerEvidence {
    evidence: StateEvidence,
    manifest: ActiveMarker,
    foreground: i32,
}

pub(super) fn cancel_finished(view: &Value) -> bool {
    view["process"]["exited"] == true
        || matches!(
            view["lifecycle_state"].as_str(),
            Some("idle" | "done" | "failed")
        )
}

fn open_cancel_channel(path: &std::path::Path) -> Result<std::fs::File, crate::proto::ErrorBody> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // Never through a link, never blocking on a FIFO, and only into a private file.
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .and_then(|file| {
            let m = file.metadata()?;
            if m.is_file()
                && m.nlink() == 1
                && m.uid() == crate::platform::sys::uid()
                && m.mode() & 0o077 == 0
            {
                Ok(file)
            } else {
                Err(std::io::Error::other("not a private regular file"))
            }
        })
        .map_err(|e| err("io", format!("control channel: {e}")))
}

/// "Enter", "a", "ctrl+c", "C-c", "alt+x", "shift+Tab", "F5" ...
pub(crate) fn parse_chord(s: &str) -> Option<KeyPress> {
    let mut mods = Mods::default();
    let parts: Vec<&str> = if s.chars().count() > 1 && s.contains('+') && !s.ends_with('+') {
        s.split('+').collect()
    } else if let Some(r) = s.strip_prefix("C-").filter(|r| !r.is_empty()) {
        mods.ctrl = true;
        vec![r]
    } else {
        vec![s]
    };
    let (key_s, mod_s) = parts.split_last()?;
    for m in mod_s {
        match m.to_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "alt" | "meta" | "opt" => mods.alt = true,
            "shift" => mods.shift = true,
            _ => return None,
        }
    }
    let key = match *key_s {
        "Enter" | "Return" => Key::Enter,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Escape" | "Esc" => Key::Escape,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Insert" => Key::Insert,
        "Delete" => Key::Delete,
        "Space" => Key::Char(' '),
        n if n.len() > 1
            && n.starts_with('F')
            && n[1..].parse::<u8>().is_ok_and(|f| (1..=12).contains(&f)) =>
        {
            Key::Function(n[1..].parse().ok()?)
        }
        n if n.chars().count() == 1 => Key::Char(n.chars().next()?),
        _ => return None,
    };
    // The encoder needs the text a key types; ctrl/alt chords are encoded from the key itself.
    let text = match key {
        Key::Char(c) if !mods.ctrl && !mods.alt => Some(if mods.shift {
            c.to_uppercase().collect()
        } else {
            c.to_string()
        }),
        Key::Enter => Some("\r".to_string()),
        Key::Tab if !mods.shift => Some("\t".to_string()),
        _ => None,
    };
    Some(KeyPress { key, mods, text })
}

impl Runtime {
    pub(crate) fn ops_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.keys" => self.x_keys(p),
            "agent.blocked" => self.x_blocked(p),
            "agent.answer" => self.x_answer(p),
            "agent.attach" => self.x_attach(p),
            "agent.release" => self.x_release(p),
            "agent.focus" => self.x_focus(p),
            "agent.cancel" => self.x_cancel(p),
            "agent.explain" => self.x_explain(p),
            "agent.manifest" => {
                Ok(self.x_inner(|i| {
                    let mut info = i.manifest.active_info();
                    if p["registration"] == true {
                        let manifest = &i.manifest.active.manifest;
                        let kinds: serde_json::Map<String, Value> = manifest.kinds.iter()
                        .filter(|(_, k)| !k.mcp_add.is_empty())
                        .map(|(name, k)| (name.clone(), json!({
                            "command": k.command.first().into_iter().collect::<Vec<_>>(),
                            "mcp_list": k.mcp_list,
                            "mcp_ownership": k.mcp_ownership,
                            "mcp_add": k.mcp_add,
                            "mcp_remove": k.mcp_remove,
                            "mcp_manual_remove": k.mcp_manual_remove,
                            "order": k.order,
                        })))
                        .collect();
                        info["registration"] = json!({"version": manifest.version, "kinds": kinds});
                    }
                    info
                }))
            }
            "agent.manifest_load" => self.x_manifest_load(p),
            "agent.manifest_rollback" => self
                .x_inner(|i| {
                    // Going back is a change too: restoring what a person approved away needs
                    // approval again. Checked and applied under one lock.
                    let changed = i.manifest.rollback_exec_changes();
                    if !changed.is_empty() && !crate::access::current().has("approve") {
                        return Err(err(
                            "denied",
                            format!(
                                "rolling back changes what {} run, install or read; that needs the approve scope",
                                changed.join(", ")
                            ),
                        ));
                    }
            let weakened = i.manifest.rollback_weakened_blocking();
            if !weakened.is_empty() && !crate::access::current().has("approve") {
                return Err(err(
                    "denied",
                    format!(
                        "rolling back changes how prompts of {} are recognised as blocked or answered; that needs the approve scope",
                        weakened.join(", ")
                    ),
                ));
            }
                    i.manifest.rollback().map_err(|e| err("conflict", e))
                })
                .map(|()| {
                    self.emit("agent.manifest", json!({"rolled_back": true}));
                    self.agent_wait.publish_all();
                    self.x_inner(|i| i.manifest.active_info())
                }),
            _ => return None,
        })
    }

    pub(super) fn send_chords(
        &self,
        sid: &str,
        chords: &[KeyPress],
    ) -> Result<bool, crate::proto::ErrorBody> {
        let gen_before = self.queue_chords(sid, chords)?;
        // Queued is not executed: report whether the program visibly reacted.
        let after = self
            .get(sid)?
            .wait_change(gen_before, Duration::from_millis(400));
        Ok(after > gen_before)
    }

    /// Queues the keys and returns at once, with the session's generation before them.
    pub(super) fn queue_chords(
        &self,
        sid: &str,
        chords: &[KeyPress],
    ) -> Result<u64, crate::proto::ErrorBody> {
        let s = self.get(sid)?;
        let gen_before = s.generation();
        for k in chords {
            match k.key {
                // Alt+letter is ESC + letter for every program, whatever the client's
                // option-as-alt preference is.
                Key::Char(c) if k.mods.alt && !k.mods.ctrl => {
                    let c = if k.mods.shift {
                        c.to_ascii_uppercase()
                    } else {
                        c
                    };
                    let mut b = vec![0x1b];
                    b.extend_from_slice(c.to_string().as_bytes());
                    s.write_raw(b);
                }
                _ => s.key_automated(k.clone()),
            }
        }
        Ok(gen_before)
    }

    fn x_keys(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let holder = p["holder"].as_str();
        let (v, sid) = self.x_guard(name, holder)?;
        let force = p["force"].as_bool().unwrap_or(false);
        self.x_human_check(&sid, force)?;
        let keys = p["keys"]
            .as_array()
            .ok_or_else(|| err("invalid_params", "keys must be a list"))?;
        if keys.is_empty() || keys.len() > MAX_KEYS {
            return Err(err("invalid_params", format!("1..={MAX_KEYS} keys")));
        }
        // Keys that type or submit would merge with, or send, a person's unsent draft. Keys that
        // answer a dialog (the agent is blocked) or only move are not held.
        let types = keys.iter().filter_map(|k| k.as_str()).any(|k| {
            let k = k.to_lowercase();
            k == "enter" || k == "return" || k == "space" || k.chars().count() == 1
        });
        if types && !force && v["state"] != "blocked" && self.draft_present(name, &sid, true)? {
            return Err(err(
                "person_draft",
                "a person has an unsent draft in this agent's input; no key was sent",
            ));
        }
        let mut chords = vec![];
        for k in keys {
            let s = k
                .as_str()
                .ok_or_else(|| err("invalid_params", "keys are strings"))?;
            chords.push(
                parse_chord(s).ok_or_else(|| err("invalid_params", format!("unknown key {s}")))?,
            );
        }
        let changed = self.send_chords(&sid, &chords)?;
        Ok(
            json!({"agent": name, "queued": chords.len(), "executed": false,
            "screen_changed": changed, "source": "observed",
            "note": "keys were queued to the terminal; whether the program acted is only what the screen shows"}),
        )
    }

    pub(super) fn blocked_info(
        self: &Arc<Self>,
        name: &str,
    ) -> Result<(Value, String, Detection, Option<AnswerEvidence>), crate::proto::ErrorBody> {
        let (mut view, sid, evidence) = if self.is_acp(name) {
            let (view, sid) = self.x_state(name)?;
            (view, sid, None)
        } else {
            let (view, sid, evidence) = self.x_state_with_evidence(name, None)?;
            (view, sid, Some(evidence))
        };
        let kind = view["kind"].as_str().unwrap_or("");
        // Use the same tail for the rule, fingerprint and routed digest.
        let text = view["text"].as_str().unwrap_or("").trim_end();
        let snapshot = evidence
            .zip(self.get(&sid).ok())
            .and_then(|(evidence, session)| {
                let snapshot = session.snapshot();
                (snapshot.generation == evidence.screen_generation
                    && !snapshot.output_ended
                    && snapshot.screen.scroll.offset == 0
                    && session.matches_screen(snapshot.generation, false))
                .then(|| {
                    evidence
                        .foreground
                        .filter(|&pgid| session.pids().1 == Some(pgid))
                        .map(|foreground| (evidence, snapshot, foreground))
                })
                .flatten()
            });
        let (mut detection, selected) = self.x_inner(|i| {
            let active = &i.manifest.active;
            let Some((evidence, snapshot, foreground)) = &snapshot else {
                return (active.detect(kind, ""), None);
            };
            let mut detection = active.detect_live(kind, &snapshot.screen);
            let selected = (view["wait"]["kind"] == "approval").then(|| {
                active.with_selection(kind, &mut detection, &snapshot.screen);
                AnswerEvidence {
                    evidence: *evidence,
                    manifest: i.manifest.active_marker.clone(),
                    foreground: *foreground,
                }
            });
            (detection, selected)
        });
        if view["state"] != "blocked" {
            detection = self.x_inner(|i| i.manifest.active.detect(kind, ""));
        } else if view["wait"]["kind"] != "approval"
            && let Some(rule) = detection.rule.as_mut()
        {
            rule.approve_keys.clear();
            rule.deny_keys.clear();
        }
        view["text"] = json!(text);
        Ok((view, sid, detection, selected))
    }

    pub(super) fn queue_approval_answer(
        &self,
        name: &str,
        sid: &str,
        selection: AnswerEvidence,
        holder: Option<&str>,
        chords: &[KeyPress],
        human_choice_denied: Option<bool>,
    ) -> Result<u64, crate::proto::ErrorBody> {
        if chords.is_empty() || chords.len() > MAX_KEYS {
            return Err(err("no_keys", "invalid approval key count"));
        }
        let evidence = selection.evidence;
        let session = self.get(sid)?;
        let mut agents = self.agents.locked();
        let agent = agents
            .get_mut(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        self.check_agent_session(name, &agent.session, Some(sid))?;
        evidence.check_agent(agent)?;
        if evidence
            .discovered_pgid
            .is_some_and(|pgid| pgid != selection.foreground)
        {
            return Err(err("foreground_changed", "discovered foreground changed"));
        }
        let queued_at = self.x_inner(|inner| {
            if inner.manifest.active_marker != selection.manifest {
                return Err(err("stale_prompt", "the approval profile changed"));
            }
            if let Some(current) = inner
                .per
                .get(name)
                .filter(|per| per.session == sid)
                .and_then(|per| per.holder.as_deref())
                && holder != Some(current)
            {
                return Err(err(
                    "taken_over",
                    format!("{name} is controlled by {current}"),
                ));
            }
            let admission = std::time::Instant::now();
            session.try_submit_answer(
                chords,
                selection.foreground,
                evidence.screen_generation,
                self.human_grace(),
            )?;
            Ok(admission)
        })?;
        if let Some(denied) = human_choice_denied
            && let Some(guard) = agent.approval_guard.as_mut().filter(|g| !g.ambiguous)
        {
            guard.answer = Some(crate::agent::ApprovalAnswer {
                at: queued_at,
                screen_generation: evidence.screen_generation,
                foreground: selection.foreground,
                denied,
            });
        }
        Ok(evidence.screen_generation)
    }

    fn x_blocked(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let (v, sid, det, _) = self.blocked_info(name)?;
        let blocked = v["state"] == "blocked";
        let pane = self.agents.locked().get(name).and_then(|a| a.pane.clone());
        // Where a person (or a client) can answer natively: the exact pane, never a guess.
        let native = json!({"session": sid, "pane": pane,
            "focus": {"action": "agent.focus", "params": {"agent": name}},
            "takeover": {"action": "agent.attach", "params": {"agent": name, "holder": "<you>"}},
            "note": "answer the prompt in the agent's own screen when no rule can answer it safely"});
        let detected = det.state == "blocked";
        Ok(
            json!({"agent": name, "blocked": blocked, "prompt_detected": detected,
            "fingerprint": if detected { json!(det.fingerprint) } else { Value::Null },
            "rule": det.rule.as_ref().map(|r| json!({"id": r.id, "confidence": r.confidence,
                "digest": r.digest(), "auto": r.auto})),
            "evidence": det.evidence,
            "can_approve": det.rule.as_ref().is_some_and(|r| !r.approve_keys.is_empty()),
            "can_deny": det.rule.as_ref().is_some_and(|r| !r.deny_keys.is_empty()),
            "source": "observed", "inferred": true, "native_screen": native,
            "prompt_digest": det.rule.as_ref().map(|r| self.prompt_digest_of(r, v["text"].as_str().unwrap_or("")))
                .map_or(Value::Null, |d| json!(d)),
            "how_to_answer": "agent.answer {agent, fingerprint, digest?, choice:approve|deny}; never answered automatically"}),
        )
    }

    fn x_answer(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let fp = req_str(p, "fingerprint")?;
        let choice = req_str(p, "choice")?;
        if !matches!(choice, "approve" | "deny") {
            return Err(err("invalid_params", "choice must be approve or deny"));
        }
        let (v, sid) = self.x_guard(name, p["holder"].as_str())?;
        let (bv, sampled_session, det, selected) = self.blocked_info(name)?;
        self.check_agent_session(name, &sampled_session, Some(&sid))?;
        if v["state"] != "blocked" || bv["state"] != "blocked" || det.state != "blocked" {
            return Err(err("not_blocked", "no approval prompt is showing"));
        }
        if det.fingerprint != fp {
            return Err(err(
                "stale_prompt",
                "the prompt on screen is not the one you saw; call agent.blocked again",
            ));
        }
        let force = p["force"].as_bool().unwrap_or(false);
        self.x_human_check(&sid, force)?;
        // The screen, not the keystroke fallback: with the cursor showing, an input line with text
        // that the prompt on screen is not itself showing is a person's draft, and Enter would
        // send it. (A hidden cursor leaves menu rows that start with a mark indistinguishable.)
        if !force
            && let Ok(Some((crate::agents::manifest::Draft::Present, row))) =
                self.input_line_text(name, &sid)
            && !det.evidence.iter().any(|e| e.contains(row.as_str()))
        {
            return Err(err(
                "person_draft",
                "a person has an unsent draft in this agent's input; no key was sent",
            ));
        }
        let rule = det.rule.ok_or_else(|| err("no_rule", "no rule matched"))?;
        let keys = if choice == "approve" {
            &rule.approve_keys
        } else {
            &rule.deny_keys
        };
        if keys.is_empty() {
            return Err(err(
                "no_keys",
                "the matching rule has no keys for this choice; answer in the native screen",
            ));
        }
        let chords: Vec<_> = keys.iter().filter_map(|k| parse_chord(k)).collect();
        // Claims a routed prompt (one answer only) and binds the answer to the full shown text.
        let claim = self.route_claim_manual(
            &sid,
            bv["text"].as_str().unwrap_or(""),
            &rule,
            p["digest"].as_str(),
        )?;
        super::approval::seam::gap_hook(self, &sid, "manual_enqueue");
        let queued = selected
            .ok_or_else(|| err("not_ready", "no current approval screen or foreground"))
            .and_then(|evidence| {
                self.queue_approval_answer(
                    name,
                    &sid,
                    evidence,
                    p["holder"].as_str(),
                    &chords,
                    Some(choice == "deny"),
                )
            });
        let generation = match queued {
            Ok(generation) => generation,
            Err(error) => {
                self.route_release_manual(&sid, claim.serial);
                return Err(error);
            }
        };
        let changed = self
            .get(&sid)?
            .wait_change(generation, Duration::from_millis(400))
            > generation;
        let by = &super::approval::who(p["by"].as_str());
        self.route_note_answer(
            name,
            &sid,
            &claim.digest,
            &rule.id,
            &claim.lines,
            claim.request.as_deref(),
            choice,
            Some(by),
        );
        self.emit(
            "agent.answered",
            json!({"agent": name, "choice": choice, "rule": rule.id, "by": by}),
        );
        Ok(
            json!({"agent": name, "choice": choice, "rule": rule.id, "keys": keys, "by": by,
            "screen_changed": changed, "source": "observed"}),
        )
    }

    fn x_attach(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let holder = req_str(p, "holder")?;
        if holder.is_empty() || holder.len() > 48 || holder.chars().any(|c| c.is_control()) {
            return Err(err("invalid_params", "bad holder"));
        }
        let sid = self.x_session(name)?;
        let takeover = p["takeover"].as_bool().unwrap_or(false);
        let r = self.x_per(name, &sid, |per| match &per.holder {
            Some(_) if takeover && !crate::access::current().has("approve") => Err(err(
                "denied",
                "taking over from another holder needs approval",
            )),
            Some(h) if h != holder && !takeover => Err(err(
                "conflict",
                format!(
                    "{name} is already controlled by another holder; pass takeover to replace it"
                ),
            )),
            _ => {
                let prev = per.holder.replace(holder.to_string());
                Ok(prev)
            }
        })?;
        self.emit(
            "agent.attached",
            json!({"agent": name, "holder": holder, "replaced": r}),
        );
        Ok(json!({"agent": name, "holder": holder, "replaced": r,
            "policy": "automation is refused while a holder is attached unless it passes the same holder"}))
    }

    fn x_release(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        let holder = p["holder"].as_str();
        // Releasing someone else's hold, or one with no holder named, is a person's call (HNB-06).
        let person = crate::access::current().has("approve");
        let freed = self.x_per(name, &sid, |per| match (&per.holder, holder) {
            (Some(h), Some(x)) if h == x => Ok(per.holder.take()),
            (Some(_), Some(_)) => Err(err("denied", "held by another holder")),
            (Some(_), None) if !person => Err(err(
                "denied",
                "this agent is held by another holder; releasing it needs approval",
            )),
            _ => Ok(per.holder.take()),
        })?;
        if freed.is_some() {
            self.emit("agent.released", json!({"agent": name, "was": freed}));
        }
        Ok(json!({"agent": name, "released": freed.is_some(), "was": freed}))
    }

    /// Focus exact pane; marking seen is tied to the focus actually succeeding, never to settling.
    fn x_focus(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        for key in ["session", "pane"] {
            if p.get(key).is_some_and(|value| !value.is_string()) {
                return Err(err("invalid_params", format!("{key} must be a string")));
            }
        }
        if p["session"].is_string() != p["pane"].is_string() {
            return Err(err(
                "invalid_params",
                "session and pane must be supplied together",
            ));
        }
        let panel = match p["panel"].as_str() {
            None => None,
            Some(v @ ("changes" | "files" | "activity")) => Some(v),
            Some(_) => {
                return Err(err(
                    "invalid_params",
                    "panel must be changes, files or activity",
                ));
            }
        };
        let (view, sid) = self.x_state(name)?;
        if let Some(expected) = p["session"].as_str()
            && expected != sid
        {
            return Err(err(
                "conflict",
                "the agent session changed; reopen the request",
            ));
        }
        // A hidden agent has no pane in the layout. The person's focus shows it first
        // (`agent.show`, in a tab of its own when it cannot go beside its lead); a tool is told
        // there is no pane.
        let view_pane = crate::agent::view_pane(&view);
        if let Some(wanted) = view_pane
            && p["pane"].as_str().is_none_or(|expected| expected == wanted)
            && !self.model.locked().panes.iter().any(|x| x.id == wanted)
        {
            let shown = crate::access::acts_for_person(&crate::access::current())
                && self
                    .call("agent.show", json!({"agent": name}))
                    .is_ok_and(|r| r["shown"] == true);
            if !shown {
                return Ok(
                    json!({"agent": name, "focused": false, "reason": "no_pane", "marked_seen": false}),
                );
            }
        }
        // The agent was named by an authorized agent.focus; showing its pane is that action. A
        // pane in a tab or workspace that is not showing is revealed, so the jump is seen (#374);
        // one that is showing is only focused, which a repeat does not announce again.
        let pane = if let (Some(expected_session), Some(expected_pane)) =
            (p["session"].as_str(), p["pane"].as_str())
        {
            let agents = self.agents.locked();
            let current = agents
                .get(name)
                .ok_or_else(|| err("conflict", "the agent is no longer available"))?;
            if current.session != expected_session || current.pane.as_deref() != Some(expected_pane)
            {
                return Err(err(
                    "conflict",
                    "the agent session or pane changed; reopen the request",
                ));
            }
            drop(agents);
            let shown = self.model.locked().pane_is_shown(expected_pane);
            let method = if shown { "pane.focus" } else { "pane.reveal" };
            crate::access::as_embedding(|| {
                self.call(
                    method,
                    json!({"pane": expected_pane, "expected_session": expected_session}),
                )
            })?;
            expected_pane
        } else {
            let Some(pane) = view_pane else {
                return Ok(
                    json!({"agent": name, "focused": false, "reason": "no_pane", "marked_seen": false}),
                );
            };
            let shown = self.model.locked().pane_is_shown(pane);
            let method = if shown { "pane.focus" } else { "pane.reveal" };
            crate::access::as_embedding(|| self.call(method, json!({"pane": pane})))?;
            pane
        };
        // The right panel follows the focused pane, so the view shown is the agent's own.
        if let Some(panel) = panel {
            crate::access::as_embedding(|| {
                self.call("panel.toggle", json!({"panel": panel, "on": true}))
            })?;
        }
        let by = p["client"].as_str().unwrap_or("client").to_string();
        let previous_unread = self.x_per_of(name, &sid, |per| std::mem::take(&mut per.unread));
        let marked_seen = previous_unread.is_some();
        if previous_unread == Some(true) {
            self.emit("agent.seen", json!({"agent": name, "by": by}));
        }
        Ok(
            json!({"agent": name, "focused": true, "pane": pane, "marked_seen": marked_seen, "by": by,
            "policy": "focus marks the agent seen (clears unread); it never settles it"}),
        )
    }

    fn x_cancel(self: &Arc<Self>, p: &Value) -> CallResult {
        self.x_cancel_in_session(p, None, None, None)
    }

    /// A task interrupt must use its recorded session and hold the approval safety gate at
    /// dispatch. Interactive cancellation retains the normal direct-action access checks.
    pub(super) fn x_cancel_in_session(
        self: &Arc<Self>,
        p: &Value,
        task_session: Option<&str>,
        task_run: Option<&str>,
        task_generation: Option<u64>,
    ) -> CallResult {
        let name = req_str(p, "agent")?;
        let holder = p["holder"].as_str();
        if let (Some(session), Some(run_id)) = (task_session, task_run) {
            let agents = self.agents.locked();
            if !agents
                .get(name)
                .is_some_and(|agent| agent.session == session && agent.run.id == run_id)
            {
                return Err(err("turn_replaced", "the worker run is no longer current"));
            }
        }
        if self.is_acp(name) {
            return self.structured_cancel(name, p, task_session, task_run, task_generation);
        }
        let (v, sid, evidence) = self.x_guard_with_evidence(name, holder, task_session)?;
        if task_generation.is_some_and(|generation| generation != evidence.generation) {
            return Err(err(
                "turn_replaced",
                "the worker has a different submission now",
            ));
        }
        let hard = p["hard"] == true;
        let was_working = v["lifecycle_state"] == "working";
        let caller = crate::access::current();
        let protected = task_session.is_some() || !caller.unlimited();
        if protected
            && (evidence.approval_guard.is_some()
                || (v["lifecycle_state"] == "blocked" && v["wait"]["kind"] != "input"))
        {
            return Err(err(
                "blocked",
                "the agent is waiting for a person's approval",
            ));
        }
        // An agent that negotiated `cancel` is asked through its control file and is not sent a
        // signal; any other agent is interrupted from the terminal.
        let adapter_cancel = self.more.live.locked().adapters.get(name).is_some_and(|a| {
            a["agreed"]
                .as_array()
                .is_some_and(|l| l.iter().any(|c| c["capability"] == "cancel"))
        });
        let path = adapter_cancel
            .then(|| {
                self.x_inner(|i| {
                    i.per
                        .get(name)
                        .filter(|per| per.session == sid)?
                        .control_path
                        .clone()
                })
            })
            .flatten();
        // Opening and checking a private file may involve filesystem work. Do that before
        // taking the guards, then perform the single bounded append under them.
        let mut control = path.as_deref().map(open_cancel_channel).transpose()?;
        let session = protected.then(|| self.get(&sid)).transpose()?;
        let mut adapter_turn = None;
        let mut send_control = || -> Result<bool, crate::proto::ErrorBody> {
            let Some(file) = control.as_mut() else {
                return Ok(false);
            };
            self.x_inner(|i| {
                let per = i
                    .per
                    .get_mut(name)
                    .filter(|per| per.session == sid && per.control_path == path)
                    .ok_or_else(|| err("agent_replaced", "agent control channel changed"))?;
                let seq = per.control_seq + 1;
                let line = json!({"op": "cancel", "id": seq, "turn": per.turn}).to_string();
                use std::io::Write;
                let mut send = || {
                    file.write_all(format!("{line}\n").as_bytes())
                        .map_err(|e| err("io", format!("control channel: {e}")))
                };
                match &session {
                    Some(session) => session.with_current_screen(evidence.screen_generation, send),
                    None => send(),
                }?;
                per.cancel_acked = false;
                per.control_seq = seq;
                adapter_turn.clone_from(&per.turn);
                Ok(true)
            })
        };
        let via_adapter = if let Some(session) = &session {
            let agents = self.agents.locked();
            let agent = agents
                .get(name)
                .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
            self.check_agent_session(name, &agent.session, Some(&sid))?;
            if task_run.is_some_and(|run_id| run_id != agent.run.id) {
                return Err(err("turn_replaced", "the worker run is no longer current"));
            }
            self.x_check_holder(name, &sid, holder)?;
            evidence.check_agent(agent)?;
            if evidence
                .discovered_pgid
                .is_some_and(|pgid| session.pids().1 != Some(pgid))
            {
                return Err(err("foreground_changed", "discovered foreground changed"));
            }
            if path.is_some() {
                send_control()?
            } else {
                session.try_submit_interrupt(
                    KeyPress {
                        key: if hard { Key::Char('c') } else { Key::Escape },
                        mods: Mods {
                            ctrl: hard,
                            ..Default::default()
                        },
                        text: None,
                    },
                    evidence.screen_generation,
                )?;
                false
            }
        } else {
            let sent = send_control()?;
            if !sent {
                self.interrupt_session(&sid, hard)?;
            }
            sent
        };
        let method = if via_adapter { "adapter" } else { "interrupt" };
        let wait = p["wait_ms"].as_u64().unwrap_or(2000).min(10_000);
        let end = std::time::Instant::now() + Duration::from_millis(wait);
        let (mut state, mut source) = (v["state"].clone(), v["source"].clone());
        let mut confirmed = false;
        let adapter_ack = || {
            via_adapter
                && self.x_inner(|i| {
                    i.per.get(name).is_some_and(|per| {
                        per.session == sid && per.cancel_acked && per.turn == adapter_turn
                    })
                })
        };
        while was_working && std::time::Instant::now() < end {
            self.poll_reports();
            match self.x_state_with_evidence(name, Some(&sid)) {
                Ok((n, _, after)) => {
                    if n["submission"] != v["submission"] {
                        break;
                    }
                    state = n["state"].clone();
                    source = n["source"].clone();
                    let adapter_stopped = adapter_turn.is_some()
                        && after.approval_guard.is_none()
                        && n["lifecycle_state"] != "blocked"
                        && source == "reported"
                        && matches!(state.as_str(), Some("idle" | "done" | "failed"))
                        && adapter_ack();
                    if cancel_finished(&n) || adapter_stopped {
                        confirmed = true;
                        break;
                    }
                }
                Err(e) if super::transient_state_error(&e) => {}
                Err(_) => break,
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.poll_reports();
        let acked = adapter_ack();
        if let Some(t) = p["task"].as_str() {
            self.packs.on_agent_cancel(self, &sid, t, confirmed);
        }
        Ok(
            json!({"agent": name, "requested": true, "method": method, "adapter_ack": acked, "confirmed": confirmed, "was_working": was_working,
            "state": state, "source": source, "submission": v["submission"],
            "note": "confirmed means the same agent is idle or has ended after working"}),
        )
    }

    fn x_explain(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let (v, sid, det, _) = self.blocked_info(name)?;
        let kind = v["kind"].as_str().unwrap_or("");
        let info = self.x_inner(|i| i.manifest.active_info());
        let report = self.x_per(name, &sid, |per| per.report_seq);
        Ok(json!({"agent": name, "kind": kind,
            "resolved": {"state": v["state"], "source": v["source"]},
            "detection": {"state": det.state, "inferred": true,
                "rule": det.rule.as_ref().map(|r| json!({"id": r.id, "state": r.state, "confidence": r.confidence, "scope": det.scope})),
                "evidence": det.evidence, "fingerprint": det.fingerprint},
            "manifest": {"source": info["source"], "sha256": info["sha256"], "version": info["version"]},
            "report_seq": report,
            "note": "evidence is redacted; detection is a screen heuristic, not the agent's own statement"}))
    }

    fn x_manifest_load(self: &Arc<Self>, p: &Value) -> CallResult {
        let (text, source) = match (p["path"].as_str(), p["json"].as_str()) {
            _ if p["url"].is_string() => {
                if p["path"].is_string() || p["json"].is_string() {
                    return Err(err(
                        "invalid_params",
                        "give exactly one of path, json or url",
                    ));
                }
                // An update source must be pinned: the digest is the provenance, so a hostile or
                // compromised server can only make the load fail.
                // The daemon would make the request itself: a token or grant (no `approve` scope)
                // cannot aim it at a local service (SEC-F19-03). A person or the app can.
                if !crate::access::current().has("approve") {
                    return Err(err(
                        "denied",
                        "loading a manifest from a url needs the approve scope; use path or json",
                    ));
                }
                let sha = p["sha256"]
                    .as_str()
                    .filter(|s| s.len() == 64)
                    .ok_or_else(|| {
                        err(
                            "invalid_params",
                            "a url needs sha256 (64 hex digits) to pin the content",
                        )
                    })?;
                let url = p["url"].as_str().unwrap_or("");
                let text = fetch_manifest(url)?;
                let got = crate::work::sha256_hex(text.as_bytes());
                if !sha.eq_ignore_ascii_case(&got) {
                    return Err(err(
                        "invalid_manifest",
                        format!("sha256 mismatch: expected {sha}, got {got}"),
                    ));
                }
                (text, format!("url:{}", super::sanitize(url, 200, false)))
            }
            (Some(path), None) => (
                {
                    let mut t = String::new();
                    std::io::Read::read_to_string(&mut self.open_read(path)?, &mut t)
                        .map_err(|e| err("invalid_params", format!("read {path}: {e}")))?;
                    t
                },
                format!("file:{path}"),
            ),
            (None, Some(j)) => (j.to_string(), "inline".to_string()),
            _ => return Err(err("invalid_params", "give exactly one of path or json")),
        };
        let expect = p["sha256"].as_str();
        // Adding or changing what a kind runs, installs or reads is a change of authority: only a
        // person or the app (`approve` scope) may do it; a token may still tune screen rules and
        // add detection-only kinds.
        self.x_inner(|i| {
            let changed = i.manifest.exec_changes(&text);
            if !changed.is_empty() && !crate::access::current().has("approve") {
                return Err(err(
                    "denied",
                    format!(
                        "this manifest adds or changes what {} run, install or read; that needs the approve scope",
                        changed.join(", ")
                    ),
                ));
            }
            let weakened = i.manifest.weakened_blocking(&text);
            if !weakened.is_empty() && !crate::access::current().has("approve") {
                return Err(err(
                    "denied",
                    format!(
                        "this manifest changes how prompts of {} are recognised as blocked or answered; that needs the approve scope",
                        weakened.join(", ")
                    ),
                ));
            }
            i.manifest
                .load(&text, &source, expect)
                .map_err(|e| err("invalid_manifest", e))?;
            // A TOML profile is kept across restarts; a JSON manifest stays per daemon run.
            i.manifest.persist_profile(&text, &source);
            Ok(())
        })?;
        self.emit("agent.manifest", json!({"loaded": source}));
        self.agent_wait.publish_all();
        Ok(self.x_inner(|i| i.manifest.active_info()))
    }
}

/// Fetches a manifest with `curl` (no shell): https only, or plain http to this machine for
/// tests and local mirrors. Bounded size and time; redirects are not followed.
fn fetch_manifest(url: &str) -> Result<String, crate::proto::ErrorBody> {
    let local_http = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|p| {
            url.strip_prefix(p)
                .is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))
        });
    if !(url.starts_with("https://") || local_http)
        || url.len() > 2048
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '@')
    {
        return Err(err(
            "invalid_params",
            "url must be https (or http to this machine), without credentials",
        ));
    }
    // `-q` first: no `~/.curlrc`; `--globoff`: `[]` and `{}` in the URL are not ranges.
    let mut curl = crate::childenv::command("curl");
    curl.args([
        "-q",
        "--globoff",
        "--silent",
        "--show-error",
        "--fail",
        "--max-time",
        "15",
        "--max-filesize",
        "262144",
        "--proto",
        "=https,http",
        "--noproxy",
        "127.0.0.1,localhost,::1",
        "--",
        url,
    ]);
    // curl's own `--max-time` is 15 s; this is the backstop if it hangs anyway.
    let out = crate::childenv::run_output(curl, crate::childenv::LOCAL_TIMEOUT, 1 << 20)
        .map_err(|e| err("unavailable", format!("curl: {e}")))?;
    if out.timed_out {
        return Err(crate::childenv::timeout_error(
            "curl",
            crate::childenv::LOCAL_TIMEOUT,
        ));
    }
    if out.success() && !out.complete {
        return Err(err(
            "invalid_manifest",
            "curl output was incomplete; the manifest was not read",
        ));
    }
    if !out.success() {
        return Err(err(
            "fetch_failed",
            super::sanitize(&String::from_utf8_lossy(&out.stderr), 300, false),
        ));
    }
    if out.stdout.len() > 256 * 1024 {
        return Err(err("invalid_manifest", "manifest too large"));
    }
    String::from_utf8(out.stdout).map_err(|_| err("invalid_manifest", "manifest is not UTF-8"))
}
