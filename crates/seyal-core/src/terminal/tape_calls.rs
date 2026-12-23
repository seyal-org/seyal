//! Tape recording and playback, paste buffers and copy mode.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::sync::LockExt;
use crate::{
    engine::api::Scroll,
    runtime::scripting::{Rec, tape_opts},
    runtime::{CallResult, Runtime, err, need, screen_text},
    terminal::{copymode, tape},
};

impl Runtime {
    pub(crate) fn tape_call(self: &Arc<Self>, m: &str, p: &Value) -> CallResult {
        match m {
            "tape.parse" => {
                let t = tape::parse_with(need(p, "text")?, &tape_opts(p)?);
                Ok(
                    json!({"ok": t.errors.is_empty(), "version": tape::VERSION, "on_error": if t.continue_on_error {"continue"} else {"stop"},
                    "steps": t.steps.iter().map(|s| s.summary()).collect::<Vec<_>>(),
                    "errors": t.errors.iter().map(|(l, m)| json!({"line": l, "message": m})).collect::<Vec<_>>()}),
                )
            }
            "tape.run" => {
                let id = need(p, "session")?;
                let s = self.get(id)?;
                let t = tape::parse_with(need(p, "text")?, &tape_opts(p)?);
                if !t.errors.is_empty() {
                    return Err(err(
                        "invalid_params",
                        format!(
                            "tape has {} error(s); line {}: {}",
                            t.errors.len(),
                            t.errors[0].0,
                            t.errors[0].1
                        ),
                    ));
                }
                let steps: Vec<Value> = t.steps.iter().map(|x| x.summary()).collect();
                if p["dry_run"].as_bool().unwrap_or(false) {
                    return Ok(json!({"dry_run": true, "ran": false, "steps": steps}));
                }
                if !p["confirm"].as_bool().unwrap_or(false) {
                    return Ok(json!({"ran": false, "needs_confirm": true, "steps": steps,
                        "note": "a tape types into a live terminal; review the steps, then repeat with confirm:true"}));
                }
                let mut results = vec![];
                let mut failed = false;
                for st in &t.steps {
                    let (ok, detail) = self.tape_step(&s, &st.op);
                    results.push(
                        json!({"line": st.line, "op": st.name(), "ok": ok, "detail": detail}),
                    );
                    if !ok {
                        failed = true;
                        if !t.continue_on_error {
                            break;
                        }
                    }
                }
                Ok(
                    json!({"ran": true, "ok": !failed, "completed": results.len(), "total": t.steps.len(), "results": results}),
                )
            }
            "tape.record_start" => {
                let id = need(p, "session")?;
                self.get(id)?;
                let mut r = self.sx.recorders.locked();
                if r.contains_key(id) {
                    return Err(err("conflict", format!("already recording {id}")));
                }
                if r.len() >= 16 {
                    return Err(err("busy", "too many recordings"));
                }
                r.insert(
                    id.into(),
                    Rec {
                        items: vec![],
                        started: Instant::now(),
                        paused: false,
                        dropped: 0,
                    },
                );
                drop(r);
                self.emit("tape.recording_started", json!({"session": id}));
                Ok(
                    json!({"session": id, "recording": true, "note": "input sent through actions is recorded until tape.record_stop; prompts asking for passwords are omitted"}),
                )
            }
            "tape.record_pause" => {
                let id = need(p, "session")?;
                let mut r = self.sx.recorders.locked();
                let rec = r
                    .get_mut(id)
                    .ok_or_else(|| err("not_found", format!("not recording {id}")))?;
                rec.paused = p["paused"].as_bool().unwrap_or(true);
                Ok(json!({"session": id, "paused": rec.paused}))
            }
            _ => {
                let id = need(p, "session")?;
                let rec = self
                    .sx
                    .recorders
                    .locked()
                    .remove(id)
                    .ok_or_else(|| err("not_found", format!("not recording {id}")))?;
                self.emit("tape.recording_stopped", json!({"session": id}));
                Ok(
                    json!({"session": id, "steps": rec.items.len(), "dropped": rec.dropped, "tape": tape::render(&rec.items)}),
                )
            }
        }
    }

    pub(crate) fn tape_step(
        &self,
        s: &Arc<crate::session::Session>,
        op: &tape::Op,
    ) -> (bool, Value) {
        use tape::Op::*;
        let text = || screen_text(&s.snapshot().screen);
        match op {
            Type(t) => {
                s.write_raw(t.clone().into_bytes());
                (true, json!(t.len()))
            }
            Send(b) => {
                s.write_raw(b.clone());
                (true, json!(b.len()))
            }
            Sleep(ms) => {
                std::thread::sleep(Duration::from_millis(*ms));
                (true, json!(ms))
            }
            Assert(t) => (
                text().contains(t.as_str()),
                json!(format!("screen contains {t:?}")),
            ),
            AssertNot(t) => (
                !text().contains(t.as_str()),
                json!(format!("screen lacks {t:?}")),
            ),
            Wait(t, ms) => {
                let end = Instant::now() + Duration::from_millis(*ms);
                loop {
                    let snap = s.snapshot();
                    if screen_text(&snap.screen).contains(t.as_str()) {
                        return (true, json!("found"));
                    }
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() || snap.exited {
                        return (false, json!(format!("timed out waiting for {t:?}")));
                    }
                    s.wait_change(snap.generation, left.min(Duration::from_millis(100)));
                }
            }
        }
    }

    // ---- buffers -------------------------------------------------------------------------------

    pub(crate) fn buffer_call(self: &Arc<Self>, m: &str, p: &Value) -> CallResult {
        // On a connection the owner is the connection's own client: it cannot be claimed or
        // forged. In process (no connection) the caller names it, or it is "anon".
        let from_connection = crate::runtime::state::current_ctx()
            .and_then(|c| c["client"].as_str().map(String::from));
        let named = p["owner"].as_str();
        if let (Some(c), Some(n)) = (&from_connection, named)
            && c != n
        {
            return Err(err(
                "denied",
                "owner is this connection's client; it cannot be set to another",
            ));
        }
        let owner = from_connection.as_deref().or(named).unwrap_or("anon");
        // Taking over or deleting another client's buffer is an admin act on a connection.
        let force = p["force"].as_bool().unwrap_or(false);
        if force && from_connection.is_some() && !crate::access::current().has("admin") {
            return Err(err("denied", "force on a buffer needs the admin scope"));
        }
        let b = &self.sx.buffers;
        match m {
            "buffer.set" => {
                let id = b
                    .locked()
                    .set(
                        p["name"].as_str(),
                        need(p, "text")?.to_string(),
                        owner,
                        crate::agents::now_ms(),
                        force,
                    )
                    .map_err(|(c, m)| err(&c, m))?;
                Ok(json!({"name": id}))
            }
            "buffer.get" => {
                let name = need(p, "name")?;
                let g = b.locked();
                let buf = g
                    .get(name)
                    .ok_or_else(|| err("not_found", format!("no buffer {name}")))?;
                Ok(
                    json!({"name": name, "text": buf.text, "owner": buf.owner, "bytes": buf.text.len()}),
                )
            }
            "buffer.list" => Ok(json!(b.locked().list())),
            "buffer.delete" => {
                let name = need(p, "name")?;
                if b.locked()
                    .delete(name, owner, force)
                    .map_err(|(c, m)| err(&c, m))?
                {
                    Ok(Value::Null)
                } else {
                    Err(err("not_found", format!("no buffer {name}")))
                }
            }
            _ => {
                let name = need(p, "name")?;
                let (text, buffer_owner) = b
                    .locked()
                    .get(name)
                    .map(|x| (x.text.clone(), x.owner.clone()))
                    .ok_or_else(|| err("not_found", format!("no buffer {name}")))?;
                // A target-restricted caller pastes only its own client's buffers: another
                // client's text is not part of the session it was limited to (AUZ-06).
                if crate::access::current().restricted() && buffer_owner != owner {
                    return Err(err(
                        "denied",
                        format!(
                            "buffer {name} belongs to another client; this connection may paste only its own buffers"
                        ),
                    ));
                }
                self.paste_checked(
                    need(p, "session")?,
                    text,
                    p["confirm"].as_bool().unwrap_or(false),
                )
            }
        }
    }

    // ---- copy mode ------------------------------------------------------------------------------

    pub(crate) fn mode_view(
        &self,
        id: &str,
        g: &[Vec<String>],
        c: &copymode::CopyMode,
        scrolled: i32,
    ) -> Value {
        json!({"session": id, "row": c.row, "col": c.col, "anchor": c.anchor.map(|a| json!({"row": a.0, "col": a.1})),
            "selection": match (c.anchor, c.sel) { (None, _) => "none", (_, copymode::Sel::Char) => "char", (_, copymode::Sel::Line) => "line", (_, copymode::Sel::Rect) => "rect" },
            "text": c.text(g, false), "scrolled": scrolled})
    }

    pub(crate) fn copymode_call(self: &Arc<Self>, m: &str, p: &Value) -> CallResult {
        let id = need(p, "session")?;
        let s = self.get(id)?;
        let snap = s.snapshot();
        let g = copymode::grid(&snap.screen);
        let no_mode = || {
            err(
                "not_found",
                format!("{id} is not in copy mode (copymode.enter)"),
            )
        };
        // Copy cursors belong to the client that entered copy mode, so two clients looking at the
        // same session never move each other's cursor or selection (STATE-023).
        let key = format!("{}\0{id}", crate::runtime::state::current_client());
        let mut modes = self.sx.modes.locked();
        if m == "copymode.enter" {
            if modes.len() >= 64 && !modes.contains_key(&key) {
                return Err(err("busy", "too many copy-mode sessions"));
            }
            let cur = snap
                .screen
                .cursor
                .map_or((0, 0), |c| (c.y as usize, c.x as usize));
            let c = copymode::CopyMode::new(cur.0.min(g.len().saturating_sub(1)), cur.1);
            let v = self.mode_view(id, &g, &c, 0);
            modes.insert(key, c);
            return Ok(v);
        }
        let c = modes.get_mut(&key).ok_or_else(no_mode)?;
        // Clamp to the current screen (it may have resized or scrolled since).
        c.row = c.row.min(g.len().saturating_sub(1));
        match m {
            "copymode.move" => {
                let motion = need(p, "motion")?;
                let count = p["count"].as_u64().unwrap_or(1).clamp(1, 10_000) as usize;
                let mv = c
                    .motion(&g, motion, count)
                    .map_err(|e| err("invalid_params", e))?;
                let mut scrolled = 0;
                let (page, hist) = (g.len() as i32, i32::MAX / 4);
                if mv.scroll != 0 {
                    let sc = mv.scroll;
                    s.scroll(if sc <= -hist {
                        Scroll::Top
                    } else if sc >= hist {
                        Scroll::Bottom
                    } else {
                        Scroll::Lines(sc)
                    });
                    scrolled = sc.clamp(-page * 1000, page * 1000);
                    // Re-read so the view and the text reflect the scrolled viewport.
                    let before = snap.generation;
                    s.wait_change(before, Duration::from_millis(300));
                }
                let g2 = copymode::grid(&s.snapshot().screen);
                Ok(self.mode_view(id, &g2, c, scrolled))
            }
            "copymode.select" => {
                match need(p, "mode")? {
                    "off" => c.anchor = None,
                    "char" => (c.sel, c.anchor) = (copymode::Sel::Char, Some((c.row, c.col))),
                    "line" => (c.sel, c.anchor) = (copymode::Sel::Line, Some((c.row, c.col))),
                    "rect" => (c.sel, c.anchor) = (copymode::Sel::Rect, Some((c.row, c.col))),
                    o => {
                        return Err(err(
                            "invalid_params",
                            format!("mode {o}: use char, line, rect or off"),
                        ));
                    }
                }
                Ok(self.mode_view(id, &g, c, 0))
            }
            "copymode.swap_ends" => {
                c.swap_ends();
                Ok(self.mode_view(id, &g, c, 0))
            }
            "copymode.search" => {
                let found = c.search(
                    &g,
                    need(p, "query")?,
                    p["backward"].as_bool().unwrap_or(false),
                );
                let mut v = self.mode_view(id, &g, c, 0);
                v["found"] = json!(found);
                Ok(v)
            }
            "copymode.state" => Ok(self.mode_view(id, &g, c, 0)),
            "copymode.cancel" => {
                modes.remove(&key);
                Ok(json!({"session": id, "copy_mode": false}))
            }
            _ => {
                let force = p["force"].as_bool().unwrap_or(false);
                if force && !crate::access::current().has("admin") {
                    return Err(err("denied", "force on a buffer needs the admin scope"));
                }
                let text = c.text(&g, p["to_end_of_line"].as_bool().unwrap_or(false));
                if !p["keep"].as_bool().unwrap_or(false) {
                    modes.remove(&key);
                }
                drop(modes);
                let name = self
                    .sx
                    .buffers
                    .locked()
                    .set(
                        p["name"].as_str(),
                        text.clone(),
                        "copymode",
                        crate::agents::now_ms(),
                        force,
                    )
                    .map_err(|(c, m)| err(&c, m))?;
                Ok(json!({"session": id, "buffer": name, "bytes": text.len(), "text": text}))
            }
        }
    }
}
