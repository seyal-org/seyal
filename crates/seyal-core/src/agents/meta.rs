//! Labels, rename, metadata with TTL, bounded reads and the report-file channel
//! (AGT-004, AGT-005, AGT-014, AGT-022, AGT-023).
//!
//! Metadata is a separate, claimed namespace. It is never an input to lifecycle state, and keys
//! that look like state are refused outright.

use crate::sync::LockExt;
use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Seek, SeekFrom},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Meta, manifest::redact, req_str, sanitize};
use crate::{
    agent::{Agent, Report, ReportDetails, State, valid_name},
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, screen_text},
};

const MAX_LABELS: usize = 16;
const MAX_META: usize = 24;
const MAX_TTL: Duration = Duration::from_secs(24 * 3600);
const RESERVED: &[&str] = &[
    "state",
    "status",
    "lifecycle",
    "approved",
    "approval",
    "blocked",
    "done",
    "success",
    "result",
];
const MAX_READ_LINES: usize = 200;
const MAX_HISTORY_LINES: usize = 2000;
const MAX_READ_BYTES: usize = 256 * 1024;

/// Blank rows at the bottom of the live screen (the history text includes them).
fn trailing_blank_rows(s: &crate::engine::api::Screen) -> u64 {
    let text = screen_text(s);
    let lines: Vec<&str> = text.lines().collect();
    let used = lines
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map_or(0, |i| i + 1);
    (s.rows.len().saturating_sub(used)) as u64
}
const REPORT_READ: u64 = 64 * 1024;

fn key_ok(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 32
        && k.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'))
}

impl Runtime {
    pub(crate) fn meta_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.label" => self.x_label(p),
            "agent.rename" => self.x_rename(p),
            "agent.describe" => self.x_describe(p),
            "agent.meta" => self.x_meta(p),
            "agent.read" => self.x_read(p),
            _ => return None,
        })
    }

    fn x_label(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        // Validate everything before applying anything.
        let mut sets: Vec<(String, Option<String>)> = vec![];
        if let Some(o) = p["labels"].as_object() {
            for (k, v) in o {
                if !key_ok(k) {
                    return Err(err("invalid_params", format!("bad label key {k}")));
                }
                match v {
                    Value::Null => sets.push((k.clone(), None)),
                    Value::String(s) => sets.push((k.clone(), Some(sanitize(s, 64, false)))),
                    _ => return Err(err("invalid_params", "label values are strings or null")),
                }
            }
        }
        let alias = match p.get("alias") {
            Some(Value::Null) => Some(None),
            Some(Value::String(s)) => Some(Some(sanitize(s, 48, false))),
            None => None,
            _ => return Err(err("invalid_params", "alias is a string or null")),
        };
        let private = p["private"].as_bool();
        self.x_per(name, &sid, |per| {
            let mut labels = per.labels.clone();
            for (k, v) in sets {
                match v {
                    Some(v) => {
                        labels.insert(k, v);
                    }
                    None => {
                        labels.remove(&k);
                    }
                }
            }
            if labels.len() > MAX_LABELS {
                return Err(err("limit", format!("at most {MAX_LABELS} labels")));
            }
            per.labels = labels;
            if let Some(a) = alias {
                per.alias = a;
            }
            if let Some(b) = private {
                per.private = b;
            }
            Ok(
                json!({"agent": name, "alias": per.alias, "labels": per.labels, "private": per.private}),
            )
        })
    }

    fn x_rename(self: &Arc<Self>, p: &Value) -> CallResult {
        let from = req_str(p, "agent")?;
        let to = req_str(p, "to")?;
        if !valid_name(to) {
            return Err(err(
                "invalid_params",
                "name must match [a-z][a-z0-9_-]{0,31}",
            ));
        }
        {
            let mut a = self.agents.locked();
            self.rename_agent_locked(&mut a, from, to)?;
            if crate::access::acts_for_person(&crate::access::current()) {
                self.mark_agent_manually_renamed(to, &a[to].session);
            }
        }
        self.emit("agent.renamed", json!({"from": from, "to": to}));
        Ok(json!({"agent": to, "was": from}))
    }

    /// Moves an agent's full identity while its registry lock is held. The caller owns the
    /// agents lock so no report can see the new name before its per-agent state and pack data.
    pub(crate) fn rename_agent_locked(
        &self,
        agents: &mut HashMap<String, Agent>,
        from: &str,
        to: &str,
    ) -> Result<(), ErrorBody> {
        if agents.contains_key(to) {
            return Err(err("conflict", format!("agent {to} already exists")));
        }
        let mut agent = agents
            .remove(from)
            .ok_or_else(|| err("not_found", format!("no agent {from}")))?;
        agent.name = to.to_string();
        self.run_renamed(&agent);
        agents.insert(to.to_string(), agent);
        for child in agents
            .values_mut()
            .filter(|child| child.parent.as_deref() == Some(from))
        {
            child.parent = Some(to.to_string());
        }
        self.x_inner(|inner| {
            if let Some(per) = inner.per.remove(from) {
                inner.per.insert(to.to_string(), per);
            }
        });
        // A grant's agent keeps belonging to the grant under its new name (F09): renaming is not
        // a way out of revocation. Agents -> ext.inner -> tokens is the documented lock order.
        for list in self.st.tokens.locked().owned.values_mut() {
            for entry in list
                .iter_mut()
                .filter(|entry| entry.0 == "agent" && entry.1 == from)
            {
                entry.1 = to.to_string();
            }
        }
        self.packs.on_agent_renamed(self, from, to);
        Ok(())
    }

    fn x_meta(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        let seq = p["seq"].as_u64().unwrap_or(0);
        let ttl = p["ttl_ms"]
            .as_u64()
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_secs(3600))
            .min(MAX_TTL);
        let patch = p["set"]
            .as_object()
            .ok_or_else(|| err("invalid_params", "set must be an object"))?;
        let mut ops: Vec<(String, Option<Value>)> = vec![];
        for (k, v) in patch {
            if !key_ok(k) {
                return Err(err("invalid_params", format!("bad key {k}")));
            }
            if RESERVED.contains(&k.as_str()) {
                return Err(err(
                    "reserved_key",
                    format!("{k} is lifecycle vocabulary; metadata cannot carry state or approval"),
                ));
            }
            ops.push((
                k.clone(),
                match v {
                    Value::Null => None,
                    Value::String(s) => Some(json!(sanitize(s, 256, false))),
                    Value::Bool(_) => Some(v.clone()),
                    Value::Number(n) if n.as_f64().is_some_and(|f| f.is_finite() && f >= 0.0) => {
                        Some(v.clone())
                    }
                    _ => {
                        return Err(err(
                            "invalid_params",
                            format!("{k}: only string, bool or non-negative number"),
                        ));
                    }
                },
            ));
        }
        self.x_per(name, &sid, |per| {
            if seq != 0 && seq <= per.meta_seq {
                return Ok(json!({"applied": false, "reason": "stale seq", "source": "claimed"}));
            }
            // A counter pushed to the top would refuse every later patch (HNB-10).
            if !super::seq_in_bounds(per.meta_seq, seq) {
                return Err(err(
                    "invalid_params",
                    format!("seq may move ahead by at most {}", super::SEQ_JUMP_MAX),
                ));
            }
            let now = Instant::now();
            let mut next: BTreeMap<String, Meta> = std::mem::take(&mut per.meta);
            next.retain(|_, m| m.expires.is_none_or(|e| e > now));
            for (k, v) in ops {
                match v {
                    Some(value) => {
                        next.insert(
                            k,
                            Meta {
                                value,
                                expires: Some(now + ttl),
                            },
                        );
                    }
                    None => {
                        next.remove(&k);
                    }
                }
            }
            if next.len() > MAX_META {
                // Refuse the whole patch; keep the previous (expired-pruned) set.
                return Err(err(
                    "limit",
                    format!("at most {MAX_META} metadata keys; remove some with null"),
                ));
            }
            per.meta = next;
            if seq != 0 {
                per.meta_seq = seq;
            }
            Ok(json!({"applied": true, "keys": per.meta.len(), "source": "claimed"}))
        })
    }

    fn x_describe(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        self.poll_reports();
        let (mut v, sid) = self.x_state(name)?;
        self.add_agent_state_projection(&mut v);
        let kids = self
            .agents
            .locked()
            .values()
            .filter(|a| a.parent.as_deref() == Some(name))
            .count();
        let inferred = {
            let text = v["text"].as_str().unwrap_or("");
            let kind = v["kind"].as_str().unwrap_or("");
            self.x_inner(|i| i.manifest.active.detect(kind, text).state)
        };
        self.x_per(name, &sid, |per| {
            let facts = self.packs.agent_facts(self, name, &sid, Some(&per.slots));
            per.meta
                .retain(|_, m| m.expires.is_none_or(|e| e > Instant::now()));
            let meta: BTreeMap<_, _> = per
                .meta
                .iter()
                .map(|(k, m)| {
                    (
                        k.clone(),
                        json!({"value": m.value, "source": "claimed",
                        "ttl_ms_left": m.expires.map(|e| e.saturating_duration_since(Instant::now()).as_millis() as u64)}),
                    )
                })
                .collect();
            Ok(json!({"agent": name, "kind": v["kind"], "session": sid, "parent": v["parent"],
                "state": {"value": v["state"], "source": v["source"], "state_id": v["state_id"], "state_word": v["state_word"], "state_priority": v["state_priority"], "inferred_from_screen": inferred},
                "alias": per.alias, "labels": per.labels, "private": per.private,
                "metadata": meta, "holder": per.holder,
                "unread": per.unread, "settled": per.settled_by.as_ref().map(|(b, t)| json!({"by": b, "at_ms": t})),
                "children": kids, "mail_unread": facts.unread_mail,
                "queued_replies": facts.queued_replies,
                "reports_rejected": per.reports_rejected}))
        })
    }

    fn x_read(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let (_, sid) = self.x_state(name)?;
        if self.x_per(name, &sid, |per| per.private) {
            return Err(err("private", "this agent's output is marked private"));
        }
        let styled = match p["format"].as_str().unwrap_or("plain") {
            "plain" => false,
            "ansi" => true,
            f => {
                return Err(err("unsupported", format!("format {f}; use plain or ansi")));
            }
        };
        let scope = p["scope"].as_str().unwrap_or("visible");
        if !matches!(scope, "visible" | "history") {
            return Err(err("invalid_params", "scope is visible or history"));
        }
        let history = scope == "history";
        let max = if history {
            MAX_HISTORY_LINES
        } else {
            MAX_READ_LINES
        };
        let n = (p["lines"].as_u64().unwrap_or(60) as usize).clamp(1, max);
        let back = p["back"].as_u64().unwrap_or(0);
        let unwrap = p["unwrap"].as_bool().unwrap_or(false);
        let session = self.get(&sid)?;
        let snap = session.snapshot();
        let (mut plain, total) = if history || unwrap {
            // `back` counts lines above the bottom of the whole scrollback; the screen's own
            // blank tail is skipped so the last real output is what `back: 0` returns.
            let tail = trailing_blank_rows(&snap.screen);
            session
                .history_text(back + tail, n, false, unwrap)?
                .ok_or_else(|| err("unavailable", "the terminal could not provide history"))?
        } else {
            let text = screen_text(&snap.screen);
            let mut lines: Vec<&str> = text.lines().collect();
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            let start = lines.len().saturating_sub(n);
            (lines[start..].join("\n"), 0)
        };
        if plain.len() > MAX_READ_BYTES {
            let mut cut = plain.len() - MAX_READ_BYTES;
            while !plain.is_char_boundary(cut) {
                cut += 1;
            }
            plain = plain[cut..].to_string();
        }
        let (mut out, mut count) = (plain.clone(), 0);
        if p["redact"].as_bool().unwrap_or(true) {
            let (o, c) = redact(&out);
            out = o;
            count = c;
        }
        let mut format = "plain";
        let mut downgraded = false;
        if styled {
            if count > 0 {
                // Escape sequences can split a secret so redaction would miss it: never emit styled
                // text for output that contained something redacted.
                downgraded = true;
            } else {
                let tail = if history || unwrap {
                    trailing_blank_rows(&snap.screen)
                } else {
                    0
                };
                let (txt, _) = if history || unwrap {
                    session
                        .history_text(back + tail, n, true, unwrap)?
                        .ok_or_else(|| {
                            err("unavailable", "the terminal could not provide history")
                        })?
                } else {
                    (crate::terminal::capture::ansi(&snap.screen), 0)
                };
                if p["redact"].as_bool().unwrap_or(true) && redact(&txt).1 > 0 {
                    downgraded = true;
                } else {
                    out = txt;
                    format = "ansi";
                }
            }
        }
        let lines = out.lines().count();
        Ok(
            json!({"agent": name, "format": format, "format_downgraded": downgraded, "text": out,
            "lines": lines, "redacted": count > 0, "redactions": count, "source": "observed",
            "scope": scope, "unwrapped": unwrap, "back": back, "total_lines": total,
            "history_lines_available": snap.screen.scroll.history, "exited": snap.exited}),
        )
    }

    fn wake_after_report(
        &self,
        name: &str,
        sid: &str,
        run_id: Option<String>,
        backlog_changed: bool,
    ) {
        let run_id = run_id.or_else(|| {
            if !backlog_changed {
                return None;
            }
            self.agents
                .locked()
                .get(name)
                .filter(|agent| agent.session == sid)
                .map(|agent| agent.run.id.clone())
        });
        if let Some(run_id) = run_id {
            self.agent_wait
                .publish_target(&crate::agent_wait::WaitTarget {
                    session: sid.to_owned(),
                    run_id,
                });
        }
    }

    /// Applies new lines from every agent's report file (bounded, validated).
    pub(crate) fn poll_reports(self: &Arc<Self>) {
        let names: Vec<String> = self.x_inner(|i| i.per.keys().cloned().collect());
        for n in names {
            let _ = self.poll_report(&n, None);
        }
    }

    pub(crate) fn poll_report(
        self: &Arc<Self>,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(), ErrorBody> {
        let sid = self.x_session(name)?;
        self.check_agent_session(name, &sid, expected)?;
        let Some((path, token)) = self.x_inner(|i| {
            i.per.get(name).filter(|p| p.session == sid).map(|p| {
                (
                    p.report_path.clone().filter(|_| !p.report_file_disabled),
                    p.token.clone(),
                )
            })
        }) else {
            // There is no registered token for this occupant, so none of its
            // queued in-band claims can be accepted.
            if let Ok(session) = self.get(&sid) {
                session.for_each_status(|_| {});
            }
            return Ok(());
        };
        // The same channel arrives in-band as OSC 7501; the token still has to match.
        if let Ok(session) = self.get(&sid) {
            let mut correlated = false;
            let mut run_id = None;
            session.for_each_status(|body| {
                if let Some(applied) = self.apply_report(name, &sid, &token, body, None) {
                    correlated |= applied.correlated;
                    run_id = Some(applied.run_id);
                }
            });
            self.wake_after_report(name, &sid, run_id, false);
            if correlated {
                let _ = self.agent_state(name, Some(&sid));
            }
        }
        let Some(path) = path else { return Ok(()) };
        let session = self.get(&sid)?;
        // Opened before the reader lease is claimed: the open never blocks (no link is followed,
        // a FIFO opens non-blocking and is then refused), so nothing in the report file's place can
        // hold the lease and keep the agent's reports pending.
        let opened = open_report_file(&path);
        let poll = session
            .begin_file_report_poll()
            .ok_or_else(|| err("report_changed", "agent report file is being read"))?;
        let Some((mut saved_offset, mut epoch, disabled)) = self.x_inner(|i| {
            i.per
                .get(name)
                .filter(|p| p.session == sid)
                .map(|p| (p.report_offset, p.report_file_epoch, p.report_file_disabled))
        }) else {
            return Err(err(
                "agent_replaced",
                "agent changed while polling its reports",
            ));
        };
        let had_backlog = poll.had_backlog();
        if disabled {
            poll.finish(false);
            self.wake_after_report(name, &sid, None, had_backlog);
            return Ok(());
        }
        let read_error = |error| {
            err(
                "report_changed",
                format!("agent report file is temporarily unreadable: {error}"),
            )
        };
        let mut f = match opened {
            Ok(file) => file,
            Err(ReportOpen::Missing) if !poll.had_backlog() => {
                poll.finish(false);
                return Ok(());
            }
            Err(ReportOpen::Missing) => {
                return Err(read_error(std::io::Error::from(
                    std::io::ErrorKind::NotFound,
                )));
            }
            Err(ReportOpen::Refused) => {
                // Not this user's private regular file: the file channel is closed for this
                // occupant (in-band reports and the screen go on), and its backlog with it.
                self.x_inner(|i| {
                    if let Some(p) = i
                        .per
                        .get_mut(name)
                        .filter(|p| p.session == sid && p.report_path.as_ref() == Some(&path))
                    {
                        p.report_file_disabled = true;
                        p.reports_rejected += 1;
                    }
                });
                poll.finish(false);
                self.wake_after_report(name, &sid, None, had_backlog);
                return Ok(());
            }
            Err(ReportOpen::Failed(error)) => return Err(read_error(error)),
        };
        let len = f.metadata().map_err(read_error)?.len();
        if len < saved_offset {
            let Some(new_epoch) = self.x_inner(|i| {
                let p = i.per.get_mut(name).filter(|p| {
                    p.session == sid
                        && p.report_offset == saved_offset
                        && p.report_file_epoch == epoch
                })?;
                p.report_file_epoch = p.report_file_epoch.checked_add(1)?;
                p.report_offset = 0;
                p.report_append_seq = 0;
                Some(p.report_file_epoch)
            }) else {
                return Ok(());
            };
            saved_offset = 0;
            epoch = new_epoch;
        }
        if len == saved_offset {
            poll.finish(false);
            self.wake_after_report(name, &sid, None, had_backlog);
            return Ok(());
        }
        // Read at most REPORT_READ bytes; a longer backlog is skipped to its tail.
        let start = if len - saved_offset > REPORT_READ {
            len - REPORT_READ
        } else {
            saved_offset
        };
        f.seek(SeekFrom::Start(start)).map_err(read_error)?;
        let mut buf = vec![];
        f.take(REPORT_READ)
            .read_to_end(&mut buf)
            .map_err(read_error)?;
        if (buf.len() as u64) < (len - start).min(REPORT_READ) {
            return Err(err(
                "report_changed",
                "agent report file changed during the read",
            ));
        }
        // Only complete lines; the partial tail is re-read next time.
        let end = buf
            .iter()
            .rposition(|b| *b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let mut position = start;
        let mut retry_sample = false;
        let mut run_id = None;
        for line in buf[..end].split_inclusive(|b| *b == b'\n').take(64) {
            position += line.len() as u64;
            if let Some(applied) = self.apply_report(
                name,
                &sid,
                &token,
                &String::from_utf8_lossy(line),
                Some((epoch, position)),
            ) {
                run_id = Some(applied.run_id);
                if applied.correlated {
                    // The reader lease can defer idle publication until this batch retires.
                    retry_sample = self.sample_agent_state(name, Some(&sid)).is_err();
                }
            }
        }
        self.x_inner(|i| {
            if let Some(p) = i.per.get_mut(name).filter(|p| p.session == sid)
                && p.report_offset == saved_offset
                && p.report_file_epoch == epoch
            {
                p.report_offset = position;
            }
        });
        let complete_lines_remaining = position < start + end as u64;
        poll.finish(complete_lines_remaining);
        self.wake_after_report(name, &sid, run_id, had_backlog != complete_lines_remaining);
        if complete_lines_remaining {
            return Err(err(
                "report_changed",
                "more complete report lines are queued",
            ));
        }
        if retry_sample {
            let _ = self.agent_state(name, Some(&sid));
        }
        Ok(())
    }

    /// Validates one report (a file line or an OSC 7501 body) and applies it.
    fn apply_report(
        self: &Arc<Self>,
        name: &str,
        sid: &str,
        token: &str,
        line: &str,
        position: Option<(u64, u64)>,
    ) -> Option<AppliedReport> {
        // Reject bad fields and mask the wait before changing the agent or its report sequence.
        let parsed = (|| {
            let v = serde_json::from_str::<Value>(line).ok()?;
            let state = report_state(&v);
            let ReportDetails { submission, wait } = ReportDetails::deserialize(&v).ok()?;
            let wait = wait
                .map(|w| w.into_wait(state, |s| self.scrub_text(s)))
                .transpose()
                .ok()?;
            Some((v, state, submission, wait))
        })();
        let Some((v, state, submission, wait)) = parsed else {
            self.x_inner(|i| {
                if let Some(p) = i.per.get_mut(name).filter(|p| p.session == sid) {
                    p.reports_rejected += 1;
                }
            });
            return None;
        };
        let dispatch = self.defer_dispatch();
        let mut agents = self.agents.locked();
        let agent = agents.get_mut(name).filter(|a| a.session == sid)?;
        let ok_token = v["token"]
            .as_str()
            .is_some_and(|t| super::token_matches(token, t));
        let seq = v["seq"].as_u64().unwrap_or(0);
        // Legacy hooks append to the occupant’s file. Its byte positions order their
        // reports independently of explicit adapter sequences and wall-clock time.
        let append_seq = position.filter(|_| v["ordering"] == "append");
        let correlated = submission
            .as_ref()
            .is_some_and(|s| agent.matches_submission(s));
        let terminal_claim = correlated || agent.submission_generation == 0;
        let accepted = self.x_inner(|i| {
            let Some(p) = i.per.get_mut(name).filter(|p| p.session == sid) else {
                return false;
            };
            let ordered = if let Some((epoch, seq)) = append_seq {
                epoch == p.report_file_epoch && seq > p.report_append_seq
            } else {
                seq > p.report_seq
            };
            if !ok_token
                || v.get("run_id").is_some_and(|id| id != &agent.run.id)
                || state == State::Unknown
                || !ordered
                || (submission.is_some() && !correlated)
            {
                p.reports_rejected += 1;
                return false;
            }
            // Lifecycle: nothing follows done except done.
            let starts_turn = submission.is_none() && agent.starts_reported_turn(state);
            if p.report_done && state != State::Done && !starts_turn {
                p.reports_rejected += 1;
                return false;
            }
            if let Some((_, seq)) = append_seq {
                p.report_append_seq = seq;
            } else {
                p.report_seq = seq;
            }
            p.report_done =
                (p.report_done && !starts_turn) || (terminal_claim && state == State::Done);
            if let Some(t) = v["turn"].as_str() {
                let t = sanitize(t, 64, false);
                p.turn = (!t.is_empty()).then_some(t);
            }
            if v["ack"] == "cancel" {
                p.cancel_acked = true;
            }
            true
        });
        if accepted {
            let run_id = agent.run.id.clone();
            let approval = state == State::Blocked
                && wait
                    .as_ref()
                    .is_some_and(|wait| wait.kind == crate::agent::WaitKind::Approval);
            let (screen_gen, work_screen, approval_screen) =
                self.report_screen(sid, state, approval);
            let msg = v["message"].as_str().map(|m| self.report_message(m));
            let reply = (correlated && matches!(state, State::Idle | State::Done | State::Failed))
                .then(|| v["reply"].as_str())
                .flatten()
                .map(|s| crate::platform::clip(&self.scrub_text(s), crate::agents_api::REPLY_MAX))
                .filter(|s| !s.trim().is_empty());
            if let Some(text) = &reply {
                crate::agents::integ::thread_push(self, agent, "reported", "reply", text);
            }
            // The file/OSC sequence is validated separately from agent.report's sequence.
            let report = Report {
                state,
                message: msg,
                seq: 0,
                id: crate::agent::next_report_id(),
                at: Instant::now(),
                wait,
                screen_gen,
                set_aside: false,
                reply,
                via: "token",
            };
            let previous_generation = agent.submission_generation;
            agent.record_report(
                report,
                correlated,
                submission.is_none(),
                work_screen,
                approval_screen,
            );
            let expired = if state == State::Working {
                self.recheck_failed_turns(agent, previous_generation, true)
            } else {
                Vec::new()
            };
            self.run_report(agent, correlated);
            let completion = if correlated {
                self.get(sid).ok().and_then(|session| {
                    self.reserve_report_completion(agent, &session, &session.snapshot())
                })
            } else {
                None
            };
            let checkpoint = (correlated
                || matches!(state, State::Working | State::Blocked)
                || (terminal_claim && matches!(state, State::Done | State::Failed)))
            .then(|| self.note_reported(name, sid, state, correlated))
            .flatten();
            if let Some(event) = completion {
                self.emit("agent.state", event);
            }
            drop(agents);
            drop(dispatch);
            self.persist_expired_failures(expired);
            if let Some((dir, turn)) = checkpoint {
                self.queue_checkpoint(name, state.to_string_lower(), dir, turn);
            }
            Some(AppliedReport { run_id, correlated })
        } else {
            None
        }
    }
}

struct AppliedReport {
    run_id: String,
    correlated: bool,
}

/// The state named by a report line; anything unrecognised is `Unknown` (rejected).
fn report_state(v: &Value) -> State {
    match v["state"].as_str() {
        Some("idle") => State::Idle,
        Some("working") => State::Working,
        Some("blocked") => State::Blocked,
        Some("done") => State::Done,
        Some("failed") => State::Failed,
        _ => State::Unknown,
    }
}

impl Runtime {
    /// A report's status line, from any channel: masked, without control characters or URL
    /// credentials, at most 1000 bytes.
    pub(crate) fn report_message(&self, m: &str) -> String {
        crate::agents::sanitize(&self.scrub_text(m), 1000, false)
    }
}

/// Why an agent's report file was not opened.
enum ReportOpen {
    /// Not there yet (the agent has not reported).
    Missing,
    /// A link, FIFO, device, hard-linked file or another user's file in its place.
    Refused,
    Failed(std::io::Error),
}

/// Opens an agent's report file without following a link or blocking on a FIFO, and only if it is
/// this user's regular file with one link.
fn open_report_file(path: &std::path::Path) -> Result<std::fs::File, ReportOpen> {
    #[cfg(test)]
    wait_admission_tests::record_report_probe(path);
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ReportOpen::Missing,
            _ if e.raw_os_error() == Some(libc::ELOOP) => ReportOpen::Refused,
            _ => ReportOpen::Failed(e),
        })?;
    let m = file.metadata().map_err(ReportOpen::Failed)?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != crate::platform::sys::uid() {
        return Err(ReportOpen::Refused);
    }
    Ok(file)
}

#[cfg(test)]
mod wait_admission_tests {
    use super::*;
    use std::{
        cell::RefCell,
        path::{Path, PathBuf},
    };

    thread_local! {
        static REPORT_FILE_PROBES: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
    }

    pub(super) fn record_report_probe(path: &Path) {
        REPORT_FILE_PROBES.with_borrow_mut(|probes| {
            if let Some(probes) = probes {
                probes.push(path.to_owned());
            }
        });
    }

    #[test]
    fn an_agent_wait_only_opens_reports_for_its_named_target() {
        let runtime = Runtime::new();
        for name in ["target", "unrelated-one", "unrelated-two"] {
            runtime
                .call(
                    "agent.start",
                    json!({"name":name,"kind":"generic",
                "argv":["/bin/sh","-c","echo 'esc to interrupt'; exec sleep 30"]}),
                )
                .unwrap();
        }
        let expected = runtime.x_inner(|inner| inner.per["target"].report_path.clone().unwrap());
        for name in ["target", "unrelated-one", "unrelated-two"] {
            let until = Instant::now() + Duration::from_secs(3);
            while !runtime
                .call("agent.get", json!({"agent":name}))
                .is_ok_and(|view| view["lifecycle_state"] == "working")
            {
                assert!(Instant::now() < until, "{name} did not become working");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        REPORT_FILE_PROBES.with_borrow_mut(|probes| *probes = Some(Vec::new()));
        let outcome = runtime
            .call(
                "agent.wait",
                json!({"agents":["target"], "until":["working"], "timeout_ms":1000}),
            )
            .unwrap();
        let probes = REPORT_FILE_PROBES.with_borrow_mut(|probes| probes.take().unwrap());
        let _ = runtime.shutdown(Duration::from_secs(5));
        assert_eq!(outcome["satisfied"], true, "{outcome}");
        assert!(
            !probes.is_empty() && probes.iter().all(|path| path == &expected),
            "one wait must read only its target's report file, got {probes:?}"
        );
    }
}
