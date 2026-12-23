//! M09 core side: CLI discoverability, headless lifecycle, config validation, directory plugins,
//! tape workflows, capture, paste safety/buffers, bells and copy mode. Every item is a typed
//! action in the registry (ADR-0002); this module only registers and routes them.

pub use crate::plugins::directory::PluginHost;
pub use crate::redact::{is_invisible, mask_literals, redact, replace_ci};
use crate::runtime::help::help_for_specs;
pub use crate::runtime::help::{help_json, help_text};
pub use crate::runtime::scripting_specs::{SPECS, handles};
use crate::sync::LockExt;
use crate::terminal::{capture, copymode, paste, tape};

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, need, screen_text},
};

/// What a standalone runtime tells the user up front (STATE-020); `standalone::NOTICE`.
pub const STANDALONE_NOTICE: &str = "standalone mode: no persistent daemon. Sessions and jobs end when this process exits, so detaching and reattaching later is not possible, and nothing is saved. Start seyald for persistence.";

pub(crate) struct Rec {
    pub(crate) items: Vec<tape::Recorded>,
    pub(crate) started: Instant,
    pub(crate) paused: bool,
    pub(crate) dropped: u64,
}

#[derive(Default)]
struct Bell {
    last: Option<Instant>,
    suppressed: u32,
}

impl Bell {
    /// Whether this bell should be announced now; returns how many were folded into it.
    fn ring(&mut self, now: Instant, min: Duration) -> Option<u32> {
        match self.last {
            Some(t) if now.duration_since(t) < min => {
                self.suppressed = self.suppressed.saturating_add(1);
                None
            }
            _ => {
                self.last = Some(now);
                Some(std::mem::take(&mut self.suppressed))
            }
        }
    }
}

type Hook = Box<dyn Fn() + Send + Sync>;

pub struct State {
    pub(crate) dir: Option<PathBuf>,
    pub(crate) buffers: Mutex<paste::Buffers>,
    pub(crate) modes: Mutex<HashMap<String, copymode::CopyMode>>,
    pub(crate) recorders: Mutex<HashMap<String, Rec>>,
    pub(crate) captures: Mutex<HashMap<String, capture::Active>>,
    /// setting key -> (file, line) for values the config file set.
    pub(crate) config_keys: crate::lockrank::Ranked<BTreeMap<String, (String, usize)>>,
    /// Name-based workspace swatches from the active TOML.
    pub(crate) workspace_colors: Mutex<BTreeMap<String, String>>,
    /// The `[environments.<name>]` tables of the active TOML (CONN-004).
    pub(crate) environments: Mutex<BTreeMap<String, crate::remote::environments::Spec>>,
    /// (path, mtime ns, length, inode) of the config file last processed by a reload.
    pub(crate) config_stamp: Mutex<Option<(String, u128, u64, u64)>>,
    /// A managed reload applied settings from this file but left its key layer for the person or
    /// service watcher to apply.
    pub(crate) config_keys_pending: Mutex<bool>,
    /// Problems found by the latest config reload (`config.issues`).
    pub(crate) config_issues: Mutex<Vec<Value>>,
    pub(crate) started: Instant,
    pub(crate) shutdown: Mutex<Option<Hook>>,
}

impl State {
    /// Clears poison on this module's locks; names the ones that had it.
    pub(crate) fn repair(&self) -> Vec<&'static str> {
        let mut out = vec![];
        crate::unpoison!(out, "buffers" => self.buffers, "copy_modes" => self.modes,
            "recorders" => self.recorders, "captures" => self.captures,
            "config_keys" => self.config_keys, "workspace_colors" => self.workspace_colors, "environments" => self.environments, "config_issues" => self.config_issues, "shutdown" => self.shutdown);
        out
    }

    pub fn new(dir: Option<PathBuf>) -> State {
        State {
            dir,
            buffers: Mutex::default(),
            modes: Mutex::default(),
            recorders: Mutex::default(),
            captures: Mutex::default(),
            config_keys: crate::lockrank::Ranked::with_default(
                crate::lockrank::rank::CONFIG_KEYS,
                "sx.config_keys",
            ),
            workspace_colors: Mutex::default(),
            environments: Mutex::default(),
            config_stamp: Mutex::default(),
            config_keys_pending: Mutex::default(),
            config_issues: Mutex::default(),
            started: Instant::now(),
            shutdown: Mutex::default(),
        }
    }
}

/// `vars` (name -> string/number/bool) and `includes` (name -> tape text) of a tape call.
pub(crate) fn tape_opts(p: &Value) -> Result<tape::Opts, ErrorBody> {
    let mut o = tape::Opts::default();
    let bad = |what: &str| err("invalid_params", format!("{what} must be an object"));
    match &p["vars"] {
        Value::Null => {}
        Value::Object(m) => {
            for (k, v) in m {
                let v = match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    _ => {
                        return Err(err(
                            "invalid_params",
                            format!("var {k} must be text, number or bool"),
                        ));
                    }
                };
                o.vars.insert(k.clone(), v);
            }
        }
        _ => return Err(bad("vars")),
    }
    match &p["includes"] {
        Value::Null => {}
        Value::Object(m) => {
            for (k, v) in m {
                let v = v
                    .as_str()
                    .ok_or_else(|| err("invalid_params", format!("include {k} must be text")))?;
                o.includes.insert(k.clone(), v.to_string());
            }
        }
        _ => return Err(bad("includes")),
    }
    Ok(o)
}

impl Runtime {
    /// Starts one bounded watcher thread that checks the config file every `every` (at least
    /// 50 ms) and reloads it when it changed. It ends when the runtime is dropped.
    pub fn start_config_watcher(self: &Arc<Self>, every: Duration) {
        let weak = Arc::downgrade(self);
        let every = every.max(Duration::from_millis(50));
        self.life.spawn("seyal-config", move |life| {
            while life.sleep(every) {
                let Some(rt) = weak.upgrade() else { return };
                let _ = rt.call("config.reload_if_changed", json!({}));
            }
        });
    }

    /// Called when `seyald` installs its stop handler.
    pub fn set_shutdown_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.sx.shutdown.locked() = Some(Box::new(hook));
    }

    pub(crate) fn setting_str(&self, key: &str) -> String {
        self.settings
            .locked()
            .get(key)
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default()
    }

    /// `term.scrollback_bytes`: the history each new pane keeps, in bytes.
    pub(crate) fn setting_scrollback(&self) -> usize {
        self.settings
            .locked()
            .get("term.scrollback_bytes")
            .and_then(|v| v.as_u64())
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(crate::engine::vt::MAX_SCROLLBACK)
    }

    pub(crate) fn record_input(&self, session: &str, bytes: Vec<u8>, typed: bool) {
        let mut r = self.sx.recorders.locked();
        let Some(rec) = r.get_mut(session) else {
            return;
        };
        if rec.paused {
            return;
        }
        if rec.items.len() >= 2000 {
            rec.dropped += 1;
            return;
        }
        // A password-style prompt on screen means this input is a secret: keep none of it.
        let secret = self.get(session).ok().is_some_and(|s| {
            let t = screen_text(&s.snapshot().screen).to_lowercase();
            t.lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .is_some_and(|l| {
                    l.contains("password") || l.contains("passphrase") || l.contains("secret")
                })
        });
        rec.items.push(tape::Recorded {
            at_ms: rec.started.elapsed().as_millis() as u64,
            bytes: if secret { vec![] } else { bytes },
            typed,
            secret,
        });
    }

    fn sent(&self, session: &str, bytes: usize) -> Value {
        json!({"mode": "raw", "session": session, "bytes": bytes, "submitted": false})
    }

    pub(crate) fn paste_checked(
        self: &Arc<Self>,
        session: &str,
        text: String,
        confirm: bool,
    ) -> CallResult {
        if text.len() > paste::MAX_PASTE {
            return Err(err(
                "too_large",
                format!("paste larger than {} bytes", paste::MAX_PASTE),
            ));
        }
        let sess = self.get(session)?;
        // A program with bracketed paste on receives the text as data it can tell from typing,
        // so multiline text cannot submit commands: no warning is needed.
        let bracketed = sess.bracketed_paste();
        let mut reasons = if bracketed {
            Vec::new()
        } else {
            paste::assess(&text)
        };
        let warn = !reasons.is_empty() && self.setting_str("term.paste_warning") != "never";
        // CONN-004: several lines into a protected pane always ask, whatever the program or the
        // paste warning says; one line without a line break goes in as before.
        let protection = (text.contains('\n') || text.contains('\r'))
            .then(|| self.session_protection(session))
            .flatten();
        if protection.is_some() {
            reasons.push("protected");
        }
        if (warn || protection.is_some()) && !confirm {
            self.get(session)?; // unknown session is an error, not a warning
            return Ok(
                json!({"sent": false, "needs_confirm": true, "reasons": reasons, "bytes": text.len(),
                "lines": text.lines().count(), "preview": paste::preview(&text, 200),
                "protected": protection,
                "next": "repeat with confirm:true to paste, or drop it"}),
            );
        }
        let n = text.len();
        self.record_input(session, text.clone().into_bytes(), false);
        self.get(session)?.paste(text);
        crate::persistence::restore::on_first_input(self, session);
        Ok(
            json!({"sent": true, "mode": "paste", "bytes": n, "warned": !reasons.is_empty(), "bracketed": bracketed}),
        )
    }

    /// Guards or extends a few existing actions before the core table sees them.
    pub(crate) fn script_intercept(
        self: &Arc<Self>,
        method: &str,
        p: &Value,
    ) -> Option<CallResult> {
        match method {
            "session.paste" => {
                // A paste named by a finished bulk transfer (larger than one message).
                if let (Some(s), Some(b)) = (p["session"].as_str(), p["bulk"].as_str()) {
                    if p["text"].is_string() {
                        return Some(Err(err("invalid_params", "give text or bulk, not both")));
                    }
                    let text = match crate::bulk::take(self, b, "paste") {
                        Ok(bytes) => match String::from_utf8(bytes) {
                            Ok(t) => t,
                            Err(_) => {
                                return Some(Err(err("invalid_params", "bulk paste is not UTF-8")));
                            }
                        },
                        Err(e) => return Some(Err(e)),
                    };
                    return Some(self.paste_checked(
                        s,
                        text,
                        p["confirm"].as_bool().unwrap_or(false),
                    ));
                }
                let (Some(s), Some(t)) = (p["session"].as_str(), p["text"].as_str()) else {
                    return None;
                };
                Some(self.paste_checked(s, t.to_string(), p["confirm"].as_bool().unwrap_or(false)))
            }
            "session.paste_image" => {
                let (Some(s), Some(path)) = (p["session"].as_str(), p["path"].as_str()) else {
                    return None;
                };
                // Record the path as input and call the core action
                self.record_input(s, path.as_bytes().to_vec(), false);
                Some(self.call_core(method, p.clone()))
            }
            "session.send_text" => {
                let (Some(s), Some(t)) = (p["session"].as_str(), p["text"].as_str()) else {
                    return None;
                };
                self.record_input(s, t.as_bytes().to_vec(), false);
                Some(
                    self.call_core(method, p.clone())
                        .map(|_| self.sent(s, t.len())),
                )
            }
            "session.type_text" => {
                if let (Some(s), Some(t)) = (p["session"].as_str(), p["text"].as_str()) {
                    self.record_input(s, t.as_bytes().to_vec(), true);
                    let n = t.len();
                    let sid = s.to_string();
                    return Some(self.call_core(method, p.clone()).map(
                        |_| json!({"mode": "type", "session": sid, "bytes": n, "submitted": false}),
                    ));
                }
                None
            }
            "session.send_key" => {
                if let (Some(s), Some(k)) = (p["session"].as_str(), p["key"].as_str()) {
                    let ctrl = p["ctrl"].as_bool().unwrap_or(false);
                    let b: Option<Vec<u8>> = match (k, ctrl) {
                        ("Enter", _) => Some(b"\r".to_vec()),
                        ("Tab", _) => Some(b"\t".to_vec()),
                        ("Escape", _) => Some(vec![0x1b]),
                        ("Backspace", _) => Some(vec![0x7f]),
                        (c, true) if c.len() == 1 && c.as_bytes()[0].is_ascii_alphabetic() => {
                            Some(vec![c.as_bytes()[0].to_ascii_lowercase() & 0x1f])
                        }
                        _ => None,
                    };
                    if let Some(b) = b {
                        self.record_input(s, b, false);
                    }
                }
                None
            }
            "session.close" => {
                if let Some(s) = p["session"].as_str() {
                    self.sx
                        .modes
                        .locked()
                        .retain(|k, _| k.rsplit('\0').next() != Some(s));
                    self.sx.recorders.locked().remove(s);
                    if let Some(c) = self.sx.captures.locked().remove(s) {
                        c.writer.locked().finish();
                    }
                }
                None
            }
            "actions.list" => {
                let mut r = self.call_core(method, p.clone());
                if let Ok(Value::Array(v)) = &mut r {
                    let with = p["presentation"] == true;
                    v.extend(self.plugin_action_specs().into_iter().map(|mut row| {
                        if with {
                            let shown = crate::presentation::for_plugin(
                                row["name"].as_str().unwrap_or(""),
                                row["description"].as_str().unwrap_or(""),
                            );
                            row["presentation"] = shown.to_json_for(row["description"].as_str());
                        }
                        row
                    }));
                    // A page of the list: `offset` rows skipped, at most `limit` returned; a short
                    // page is the last. Absent both, the whole registry.
                    let offset = p["offset"].as_u64().unwrap_or(0) as usize;
                    let limit = p["limit"]
                        .as_u64()
                        .map_or(usize::MAX, |l| l.min(1000) as usize);
                    if p["offset"].is_u64() || p["limit"].is_u64() {
                        *v = std::mem::take(v)
                            .into_iter()
                            .skip(offset)
                            .take(limit)
                            .collect();
                    }
                }
                Some(r)
            }
            _ => None,
        }
    }

    pub(crate) fn script_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "help" | "actions.describe" => {
                let action = if m == "actions.describe" {
                    Some(need(&p, "action")?)
                } else {
                    p["action"].as_str()
                };
                help_for_specs(&self.action_specs(), action).map_err(|(c, m)| err(&c, m))
            }
            "api.schema" => {
                let mut v = crate::api_schema::build(&self.action_specs());
                if let Some(a) = p["action"].as_str() {
                    let m = v["methods"]
                        .as_array()
                        .and_then(|l| l.iter().find(|m| m["name"] == a))
                        .cloned()
                        .ok_or_else(|| err("not_found", format!("no action {a}")))?;
                    v["methods"] = json!([m]);
                }
                Ok(v)
            }
            "core.status" => Ok(
                json!({"running": true, "version": env!("CARGO_PKG_VERSION"), "protocol": crate::proto::VERSION,
                "pid": std::process::id(), "uptime_secs": self.sx.started.elapsed().as_secs(),
                "sessions": self.sessions.locked().len(), "events": self.last_seq(),
                "mode": if self.st.standalone.load(std::sync::atomic::Ordering::SeqCst) { "standalone" } else if self.sx.shutdown.locked().is_some() { "daemon" } else { "embedded" },
                "live_detach": self.sx.shutdown.locked().is_some(),
                "mode_note": if self.st.standalone.load(std::sync::atomic::Ordering::SeqCst) { STANDALONE_NOTICE } else { "" }}),
            ),
            "core.shutdown" => {
                let g = self.sx.shutdown.locked();
                let Some(h) = g.as_ref() else {
                    return Err(err(
                        "unsupported",
                        "not running under seyald; nothing to stop",
                    ));
                };
                h();
                Ok(json!({"stopping": true}))
            }
            "target.resolve" => self.resolve_target(need(&p, "target")?),
            m if m.starts_with("config.") => self.config_call(m, &p),
            m if m.starts_with("hooks.") => self.hooks_call(m, p),
            "session.run" => self.session_run(&p),
            "session.clear" | "session.reset" => self.clear_reset(m, &p),
            "pane.capture" | "capture.start" | "capture.stop" | "capture.list"
            | "capture.prune" => self.capture_call(m, &p),
            m if m.starts_with("tape.") => self.tape_call(m, &p),
            m if m.starts_with("buffer.") => self.buffer_call(m, &p),
            m if m.starts_with("copymode.") => self.copymode_call(m, &p),
            m if m.starts_with("plugin.") => self.plugin_ext_call(m, p),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

/// Entry from `Runtime::call`: guard/extend certain actions before the core table.
pub(crate) fn intercept(rt: &Arc<Runtime>, method: &str, p: &Value) -> Option<CallResult> {
    rt.script_intercept(method, p)
}

/// Starts the bell watcher: announces `session.bell` events, rate-limited per session.
pub(crate) fn start_watchers(rt: &Arc<Runtime>) {
    let weak: Weak<Runtime> = Arc::downgrade(rt);
    rt.life.spawn("seyal-bell", move |life| {
        let mut state: HashMap<String, Bell> = HashMap::new();
        // Sessions whose pane close was already tried: a close that fails is not retried every tick.
        let mut close_tried: std::collections::HashSet<String> = Default::default();
        loop {
            if !life.sleep(Duration::from_millis(150)) {
                return;
            }
            let Some(rt) = weak.upgrade() else { return };
            let sessions: Vec<(String, Arc<crate::session::Session>)> = rt
                .sessions
                .locked()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            state.retain(|k, _| sessions.iter().any(|(s, _)| s == k));
            let (mode, min) = {
                let s = rt.settings.locked();
                (
                    s.get("term.bell")
                        .and_then(|v| v.as_str().map(String::from))
                        .unwrap_or_else(|| "visual".into()),
                    s.get("term.bell_min_interval_ms")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1000),
                )
            };
            for (id, s) in &sessions {
                // A program's OSC 52 write is untrusted output: remote-origin policy.
                for text in s.take_clipboard() {
                    let _ = rt.clipboard_apply(&text, true, Some(id));
                }
            }
            close_tried.retain(|k| sessions.iter().any(|(s, _)| s == k));
            rt.close_exited_panes(&sessions, &mut close_tried);
            for (id, s) in sessions {
                if !s.take_bell() || mode == "none" {
                    continue;
                }
                if let Some(folded) = state
                    .entry(id.clone())
                    .or_default()
                    .ring(Instant::now(), Duration::from_millis(min))
                {
                    rt.emit(
                        "session.bell",
                        json!({"session": id, "style": mode, "suppressed": folded}),
                    );
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bell_is_rate_limited_and_counts_suppressed() {
        let mut b = Bell::default();
        let t0 = Instant::now();
        let min = Duration::from_millis(1000);
        assert_eq!(b.ring(t0, min), Some(0));
        assert_eq!(b.ring(t0 + Duration::from_millis(100), min), None);
        assert_eq!(b.ring(t0 + Duration::from_millis(200), min), None);
        assert_eq!(b.ring(t0 + Duration::from_millis(1100), min), Some(2));
    }

    #[test]
    fn help_is_generated_from_the_registry() {
        let h = help_json(Some("session.run")).unwrap();
        assert_eq!(h["scope"], "input");
        assert_eq!(h["mcp_tool"], "session_run");
        assert!(
            h["example"]
                .as_str()
                .unwrap()
                .contains("\"session\":\"<session>\""),
            "{h}"
        );
        assert!(!h["example"].as_str().unwrap().contains("timeout_ms"));
        let e = help_json(Some("session.runn")).unwrap_err();
        assert_eq!(e.0, "not_found");
        assert!(e.1.contains("session.run"));
        assert!(help_json(None).unwrap().as_array().unwrap().len() > 100);
    }
}
