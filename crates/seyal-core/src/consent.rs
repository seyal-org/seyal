//! Consent settings and the config file (consent hardening). A setting only a person may change
//! (`settings::CONSENT_KEYS`) is no longer applied just because the config file says so: the file
//! is text any program of the user's can edit. Core remembers the value a person last approved
//! for each such key (kept with the settings store, not in the config file) and, when the file
//! asks for a different one, holds the change, keeps the approved value and raises an ordinary
//! approval request. Only a caller with `approve` can answer it (`request.answer`), and a no
//! (or a request that lapsed) is remembered so the same file content does not ask again.
//!
//! The record is built at start from the settings store alone (`Consent::adopting`), never from
//! the config file, so a file written while no record existed is held, not adopted.
//! `docs/design/consent-hardening.md` has the threat model and what this does not cover.

use std::{collections::BTreeMap, sync::Arc};

use serde_json::{Value, json};

use crate::{
    profiles::{OPT_IN_TOKEN, is_opt_in},
    requests::Status,
    runtime::Runtime,
    runtime::scripting::ConfigSource,
    settings::{CONSENT_KEYS, DEFS, is_consent_key},
    sync::LockExt,
};

/// Key of the record inside the settings store (older builds drop it as an unknown setting).
pub(crate) const STORE_KEY: &str = "_consent";
/// How long a held change waits for an answer: the longest a request may stay open.
const HOLD_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Longest value shown in a request's text.
const SHOWN: usize = 48;
/// After a no, a different file value for the same key waits this long before it asks again
/// (the change stays listed as held meanwhile): a file that flips often cannot flood the person.
const REASK: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// A file value waiting for a person's answer.
pub(crate) struct Pending {
    pub value: Value,
    /// The file no longer sets the key, so the change is back to the default.
    pub reset: bool,
    pub request: String,
    pub source: String,
    pub line: usize,
}

#[derive(Default)]
pub(crate) struct Consent {
    /// The record exists (always, once loaded; it is written at the first start).
    pub(crate) initialised: bool,
    /// A person enabled Type in All Panes after the first-use question.
    pub(crate) broadcast_accepted: bool,
    pub(crate) approved: BTreeMap<String, Value>,
    pub(crate) denied: BTreeMap<String, Value>,
    /// At most one per consent key. Not stored: a restart asks again if the file still differs.
    pub(crate) pending: BTreeMap<String, Pending>,
    /// Requests whose change a person's own `settings.set` made moot; cancelled after the lock.
    superseded: Vec<String>,
    /// When each key last got a no. Not stored.
    no_at: BTreeMap<String, std::time::Instant>,
    /// The record was made at start and is not on disk yet.
    pub(crate) unsaved: bool,
    /// Which `mcp.grant` opt-in this is, while it is on: work made under it carries this id, so
    /// turning it off ends that work for good and a later opt-in does not bring it back. Stored,
    /// because schedules outlive a restart.
    pub(crate) opt_in: Option<String>,
}

impl Consent {
    pub(crate) fn from_store(v: &Value, had_store: bool) -> Consent {
        let pick = |name: &str| -> BTreeMap<String, Value> {
            v[name]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, val)| {
                    DEFS.iter().find(|d| d.key == k.as_str()).is_some_and(|d| {
                        is_consent_key(d.key) && crate::settings::validate(d, val).is_ok()
                    })
                })
                .map(|(k, val)| (k.clone(), val.clone()))
                .collect()
        };
        let mut approved = pick("approved");
        if had_store && !approved.get("mcp.grant").is_some_and(Value::is_boolean) {
            approved.insert("mcp.grant".into(), json!(false));
        }
        // A record from before opt-ins had ids: stored work names its opt-in by the bare marker.
        let opt_in = match v.get("opt_in") {
            None => Some(OPT_IN_TOKEN.to_owned()),
            Some(id) => id.as_str().filter(|id| is_opt_in(id)).map(str::to_owned),
        };
        Consent {
            initialised: true,
            approved,
            opt_in,
            denied: pick("denied"),
            broadcast_accepted: v["broadcast_accepted"] == true,
            ..Default::default()
        }
    }

    /// The record for a store that has none. `stored` is what the store held: when it held
    /// anything, its consent values were applied by an older build and are adopted; a first
    /// install, a missing or damaged store gets the defaults. Never reads the config file.
    pub(crate) fn adopting(stored: &BTreeMap<String, Value>, had_store: bool) -> Consent {
        let approved = CONSENT_KEYS
            .iter()
            .filter_map(|k| {
                let d = def(k)?;
                let v = match stored.get(*k) {
                    Some(v) if had_store => v.clone(),
                    // Existing installations predate the fresh-install MCP default. An
                    // absent value there represented the old implicit opt-in choice: off.
                    _ if *k == "mcp.grant" && had_store => json!(false),
                    _ => (d.default)(),
                };
                Some(((*k).to_owned(), v))
            })
            .collect();
        Consent {
            initialised: true,
            approved,
            // As in `from_store`: what the older build stored under its opt-in keeps running.
            // `renew_opt_in` clears this while `mcp.grant` is off.
            opt_in: had_store.then(|| OPT_IN_TOKEN.to_owned()),
            unsaved: true,
            ..Default::default()
        }
    }

    pub(crate) fn to_store(&self) -> Value {
        json!({"approved": self.approved, "denied": self.denied, "opt_in": self.opt_in,
            "broadcast_accepted": self.broadcast_accepted})
    }

    /// A person set `key` to `value` (or reset it): that is the approved value now. A held file
    /// change for the key is moot; the file's value is remembered as not wanted.
    pub(crate) fn approve(&mut self, key: &str, value: &Value) {
        if !is_consent_key(key) {
            return;
        }
        self.approved.insert(key.to_owned(), value.clone());
        self.denied.remove(key);
        if let Some(p) = self.pending.remove(key) {
            self.denied.insert(key.to_owned(), p.value);
            self.superseded.push(p.request);
        }
    }
}

impl crate::settings::Settings {
    /// Called under the lock by everything that may change `mcp.grant`: an opt-in that is off has
    /// no id, and one that was just turned on gets an id nothing stored can hold.
    pub(crate) fn renew_opt_in(&mut self) {
        let on = self.get("mcp.grant").and_then(|v| v.as_bool()) == Some(true);
        if !on {
            self.consent.opt_in = None;
        } else if self.consent.opt_in.is_none() {
            // Without randomness there is no id, so nothing is granted.
            self.consent.opt_in = crate::private::random_hex(8)
                .ok()
                .map(|r| format!("{OPT_IN_TOKEN}:{r}"));
        }
    }

    /// The id of the opt-in in force, `None` while `mcp.grant` is off.
    pub(crate) fn opt_in(&self) -> Option<&str> {
        self.consent.opt_in.as_deref()
    }
}

pub(crate) fn shown(v: &Value) -> String {
    let t = match v {
        Value::Bool(true) => "on".to_owned(),
        Value::Bool(false) => "off".to_owned(),
        Value::String(s) if s.is_empty() => "(empty)".to_owned(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let t: String = t
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if t.chars().count() > SHOWN {
        format!("{}...", t.chars().take(SHOWN).collect::<String>())
    } else {
        t
    }
}

fn def(key: &str) -> Option<&'static crate::settings::Def> {
    DEFS.iter().find(|d| d.key == key)
}

fn label_of(key: &str) -> (String, &'static str) {
    def(key).map_or_else(|| (key.to_owned(), ""), crate::settings_meta::search_text)
}

impl Runtime {
    /// What a reload of the config file asks of the consent keys, settled: values equal to the
    /// approved one need nothing; a different one is held and asked about. Updates which keys
    /// the file supplies (`config_keys`). Never changes a consent setting itself.
    pub(crate) fn consent_reload(
        self: &Arc<Self>,
        src: &str,
        file: &BTreeMap<String, (Value, usize)>,
    ) {
        // What the file asks: its value, or the default for a key it used to set and no longer does.
        let wanted: Vec<(&'static str, Value, usize, bool)> = CONSENT_KEYS
            .iter()
            .filter(|k| self.device_policy.lock(k).is_none())
            .filter_map(|k| match file.get(*k) {
                Some((v, line)) => Some((*k, v.clone(), *line, false)),
                None if self.sx.config_keys.locked().contains_key(*k) => {
                    def(k).map(|d| (*k, (d.default)(), 0, true))
                }
                None => None,
            })
            .collect();
        for k in CONSENT_KEYS {
            let want = wanted.iter().find(|w| w.0 == k);
            let (approved, pending_req) = {
                let s = self.settings.locked();
                (
                    s.consent.approved.get(k).cloned().or_else(|| s.get(k)),
                    s.consent
                        .pending
                        .get(k)
                        .map(|p| (p.value.clone(), p.request.clone(), p.reset)),
                )
            };
            let Some((_, value, line, reset)) = want else {
                // The file says nothing about it: any held ask is withdrawn.
                self.consent_drop(k, pending_req.map(|p| p.1), false);
                continue;
            };
            if Some(value) == approved.as_ref() {
                self.consent_drop(k, pending_req.map(|p| p.1), false);
                if *reset {
                    self.sx.config_keys.locked().remove(k);
                } else {
                    self.sx
                        .config_keys
                        .locked()
                        .insert(k.to_owned(), ConfigSource::applied(src.to_owned(), *line));
                }
                continue;
            }
            if self.settings.locked().consent.denied.get(k) == Some(value) {
                continue;
            }
            if pending_req
                .as_ref()
                .is_some_and(|p| &p.0 == value && p.2 == *reset)
            {
                // The same ask, perhaps from another file or line by now.
                if let Some(p) = self.settings.locked().consent.pending.get_mut(k) {
                    p.source = src.to_owned();
                    p.line = *line;
                }
                continue;
            }
            self.consent_drop(k, pending_req.map(|p| p.1), false);
            let waiting = self
                .settings
                .locked()
                .consent
                .no_at
                .get(k)
                .is_some_and(|t| t.elapsed() < REASK);
            if waiting {
                // Listed as held, asked about once the wait is over (`consent_settle`).
                self.settings.locked().consent.pending.insert(
                    k.to_owned(),
                    Pending {
                        value: value.clone(),
                        reset: *reset,
                        request: String::new(),
                        source: src.to_owned(),
                        line: *line,
                    },
                );
                continue;
            }
            self.consent_hold(k, value, *reset, src, *line, approved.as_ref());
        }
    }

    /// A held change's request may only be answered or dismissed by a caller with `approve`: a
    /// cancel by anyone else would otherwise end the ask and leave the change looking handled.
    pub(crate) fn consent_guard(&self, id: &str) -> Result<(), crate::proto::ErrorBody> {
        let held = self
            .settings
            .locked()
            .consent
            .pending
            .values()
            .any(|p| p.request == id);
        if held && !crate::access::current().has("approve") {
            return Err(crate::runtime::err(
                "denied",
                "this request holds a change to a setting only a person may make; answer it from Seyal (or with an approving client)",
            ));
        }
        Ok(())
    }

    /// Forgets a held ask (and cancels its request) and, when asked, a remembered no.
    fn consent_drop(self: &Arc<Self>, key: &str, request: Option<String>, keep_denied: bool) {
        {
            let mut s = self.settings.locked();
            s.consent.pending.remove(key);
            if !keep_denied {
                s.consent.denied.remove(key);
            }
        }
        if let Some(id) = request.filter(|i| !i.is_empty()) {
            self.withdraw_request(&id, "file changed");
        }
    }

    fn consent_hold(
        self: &Arc<Self>,
        key: &'static str,
        value: &Value,
        reset: bool,
        src: &str,
        line: usize,
        current: Option<&Value>,
    ) {
        let (label, help) = label_of(key);
        let from = current.map_or_else(|| "its default".to_owned(), shown);
        let to = if reset {
            "its default".to_owned()
        } else {
            shown(value)
        };
        let title = format!(
            "The config file changes \u{201c}{label}\u{201d} from {from} to {to}. Apply this change?"
        );
        let detail = format!(
            "{help}\n\nApply makes this the setting. Keep current leaves it as it is, and the config file will not ask again until it is changed."
        );
        let params = json!({"key": key, "value": value});
        let mut review = self.approval_review("settings.set", &params, None);
        review["asked_by"] = json!({"kind": "client", "client": "config file"});
        review["summary"] = json!(title);
        review["consequence"] = json!(help);
        let made = self.request_create_reviewed(
            json!({"kind": "approve", "title": title, "detail": detail,
                "timeout_ms": HOLD_MS, "on_timeout": false}),
            review,
        );
        if let Ok(r) = made
            && let Some(id) = r["id"].as_str()
        {
            self.settings.locked().consent.pending.insert(
                key.to_owned(),
                Pending {
                    value: value.clone(),
                    reset,
                    request: id.to_owned(),
                    source: src.to_owned(),
                    line,
                },
            );
        }
    }

    /// Writes an approved consent value (or its default, for `None`) with the approved record.
    /// Only reached from an answered request.
    fn apply_consent_value(
        self: &Arc<Self>,
        key: &str,
        value: Option<&Value>,
        src: &str,
        line: usize,
    ) {
        let Some(d) = def(key) else { return };
        let seq = {
            let mut s = self.settings.locked();
            if crate::runtime::refuse_if_handed_off(&s.store.frozen).is_err() {
                return;
            }
            let now = match value {
                Some(v) => {
                    s.values.insert(key.to_owned(), v.clone());
                    self.sx
                        .config_keys
                        .locked()
                        .insert(key.to_owned(), ConfigSource::applied(src.to_owned(), line));
                    v.clone()
                }
                None => {
                    s.values.remove(key);
                    self.sx.config_keys.locked().remove(key);
                    (d.default)()
                }
            };
            s.consent.approved.insert(key.to_owned(), now);
            s.consent.denied.remove(key);
            s.consent.pending.remove(key);
            s.renew_opt_in();
            s.save()
        };
        let _ = self.acknowledge_settings(seq);
        match value {
            Some(v) => {
                self.emit(
                    "settings.changed",
                    json!({"key": key, "value": v, "scope": "shared", "client": null}),
                );
            }
            None => {
                self.emit(
                    "settings.changed",
                    json!({"key": key, "reset": true, "client": null}),
                );
            }
        }
        self.pack_setting_changed(key);
        if key == "mcp.grant" {
            self.opt_in_changed();
        }
    }

    /// Acts on answered requests: a yes applies the held value, a no (or a lapsed or cancelled
    /// request) keeps the approved one and remembers the refused value. Called when a request is
    /// answered and on the sweeper's tick, so it works the same with or without a window.
    pub(crate) fn consent_settle(self: &Arc<Self>) {
        // Moot asks (a person set the key themselves) are cancelled first.
        let moot = std::mem::take(&mut self.settings.locked().consent.superseded);
        for id in moot {
            self.withdraw_request(&id, "superseded");
        }
        let held: Vec<(String, String)> = self
            .settings
            .locked()
            .consent
            .pending
            .iter()
            .map(|(k, p)| (k.clone(), p.request.clone()))
            .collect();
        for (key, id) in held {
            if id.is_empty() {
                // Waiting out the pause after a no: ask now if it is over.
                let due = {
                    let mut s = self.settings.locked();
                    let over = s
                        .consent
                        .no_at
                        .get(&key)
                        .is_none_or(|t| t.elapsed() >= REASK);
                    if over {
                        s.consent.pending.remove(&key)
                    } else {
                        None
                    }
                };
                if let (Some(p), Some(k)) = (due, CONSENT_KEYS.iter().find(|k| **k == key)) {
                    let current = self.settings.locked().consent.approved.get(*k).cloned();
                    self.consent_hold(k, &p.value, p.reset, &p.source, p.line, current.as_ref());
                }
                continue;
            }
            let verdict = {
                let rq = self.requests.locked();
                rq.items.get(&id).map(|r| {
                    (
                        r.status.clone(),
                        r.answer.clone(),
                        r.resolved_by.as_deref() == Some("core"),
                    )
                })
            };
            match verdict {
                Some((Status::Pending, ..)) | Some((_, _, true)) => {}
                Some((Status::Answered, Some(Value::Bool(true)), false)) => {
                    let p = self.settings.locked().consent.pending.remove(&key);
                    if let Some(p) = p {
                        self.apply_consent_value(
                            &key,
                            (!p.reset).then_some(&p.value),
                            &p.source,
                            p.line,
                        );
                    }
                }
                Some(_) => {
                    let mut s = self.settings.locked();
                    if let Some(p) = s.consent.pending.remove(&key) {
                        s.consent.denied.insert(key.clone(), p.value);
                        s.consent
                            .no_at
                            .insert(key.clone(), std::time::Instant::now());
                        let seq = s.save();
                        drop(s);
                        let _ = self.acknowledge_settings(seq);
                    }
                }
                None => {
                    self.settings.locked().consent.pending.remove(&key);
                }
            }
        }
    }

    /// Held and declined file values, as `config.issues` rows.
    pub(crate) fn consent_issues(&self) -> Vec<Value> {
        let s = self.settings.locked();
        let src = |p: &Pending| p.source.clone();
        let mut out = vec![];
        for (k, p) in &s.consent.pending {
            let (label, _) = label_of(k);
            let mut issue = json!({"line": p.line, "field": k, "source": src(p), "held": "approval",
                "message": format!("held for approval: the config file sets \u{201c}{label}\u{201d} to {}; the current value stays until it is approved{}",
                    if p.reset { "its default".to_owned() } else { shown(&p.value) },
                    if p.request.is_empty() { " (it will ask again shortly)".to_owned() } else { format!(" (request {})", p.request) })});
            if !p.request.is_empty() {
                issue["request"] = json!(p.request);
            }
            out.push(issue);
        }
        for (k, v) in &s.consent.denied {
            let (label, _) = label_of(k);
            out.push(json!({"line": 0, "field": k, "source": "", "held": "declined",
                "message": format!("not applied: you kept the current \u{201c}{label}\u{201d}; the config file says {} (change the file, or set it in Seyal)", shown(v))}));
        }
        out
    }

    /// For `config.check`: what a reload of the file `src` with `values` would ask of the consent
    /// keys, and how far that is. A key `src` used to set and no longer does asks for its default;
    /// `src` is empty when the config file is gone, which then sets nothing.
    /// "Held" is said only of the very change that waits: same file, same value.
    pub(crate) fn consent_preview(
        &self,
        src: &str,
        values: &BTreeMap<String, (Value, usize)>,
    ) -> Vec<Value> {
        let s = self.settings.locked();
        let supplied = self.sx.config_keys.locked();
        if !s.consent.initialised {
            return vec![];
        }
        let mut out = vec![];
        for k in CONSENT_KEYS {
            let (value, line, reset) = match (values.get(k), def(k)) {
                (Some((v, line)), _) => (v.clone(), *line, false),
                (None, Some(d))
                    if supplied
                        .get(k)
                        .is_some_and(|entry| src.is_empty() || entry.file == src) =>
                {
                    ((d.default)(), 0, true)
                }
                _ => continue,
            };
            let current = s.consent.approved.get(k).cloned().or_else(|| s.get(k));
            if current.as_ref() == Some(&value) {
                continue;
            }
            let held = s
                .consent
                .pending
                .get(k)
                .is_some_and(|p| p.value == value && p.reset == reset && p.source == src);
            let state = if held {
                "held for approval"
            } else if s.consent.denied.get(k) == Some(&value) {
                "declined"
            } else {
                "would be held for approval"
            };
            let mut row =
                json!({"key": k, "value": value, "line": line, "current": current, "state": state});
            if reset {
                row["removed"] = json!(true);
            }
            out.push(row);
        }
        out
    }
}
