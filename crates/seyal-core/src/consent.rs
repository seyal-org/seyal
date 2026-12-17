//! Consent settings and the config file (consent hardening). A setting only a person may change
//! (`settings::CONSENT_KEYS`) is no longer applied just because the config file says so: the file
//! is text any program of the user's can edit. Core remembers the value a person last approved
//! for each such key (kept with the settings store, not in the config file) and, when the file
//! asks for a different one, holds the change, keeps the approved value and raises an ordinary
//! approval request. Only a caller with `approve` can answer it (`request.answer`), and a no
//! (or a request that lapsed) is remembered so the same file content does not ask again.
//!
//! First run of a build with this feature has no record: the values in force then (the config
//! file's included) are adopted as approved once, so nobody is asked about a choice they made.
//! `docs/design/consent-hardening.md` has the threat model and what this does not cover.

use std::{collections::BTreeMap, sync::Arc};

use serde_json::{Value, json};

use crate::{
    requests::Status,
    runtime::Runtime,
    settings::{CONSENT_KEYS, DEFS, is_consent_key},
    sync::LockExt,
};

/// Key of the record inside the settings store (older builds drop it as an unknown setting).
pub(crate) const STORE_KEY: &str = "_consent";
/// How long a held change waits for an answer: the longest a request may stay open.
const HOLD_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Longest value shown in a request's text.
const SHOWN: usize = 48;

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
    /// A record exists: before it does, the first reload adopts what is in force.
    pub(crate) initialised: bool,
    pub(crate) approved: BTreeMap<String, Value>,
    pub(crate) denied: BTreeMap<String, Value>,
    /// At most one per consent key. Not stored: a restart asks again if the file still differs.
    pub(crate) pending: BTreeMap<String, Pending>,
    /// Requests whose change a person's own `settings.set` made moot; cancelled after the lock.
    superseded: Vec<String>,
}

impl Consent {
    pub(crate) fn from_store(v: &Value) -> Consent {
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
        Consent {
            initialised: true,
            approved: pick("approved"),
            denied: pick("denied"),
            ..Default::default()
        }
    }

    pub(crate) fn to_store(&self) -> Value {
        json!({"approved": self.approved, "denied": self.denied})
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

fn shown(v: &Value) -> String {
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
            .filter_map(|k| match file.get(*k) {
                Some((v, line)) => Some((*k, v.clone(), *line, false)),
                None if self.sx.config_keys.locked().contains_key(*k) => {
                    def(k).map(|d| (*k, (d.default)(), 0, true))
                }
                None => None,
            })
            .collect();
        // Only the service itself (the watcher at start) or a person adopts; a caller without
        // `approve` that gets here first is held like any other change.
        let first =
            !self.settings.locked().consent.initialised && crate::access::current().has("approve");
        if first {
            // Adopt what is in force, the file's values included, once.
            let mut s = self.settings.locked();
            for k in CONSENT_KEYS {
                let now = wanted
                    .iter()
                    .find(|w| w.0 == k)
                    .map(|w| w.1.clone())
                    .or_else(|| s.get(k));
                if let Some(v) = now {
                    s.consent.approved.insert(k.to_owned(), v);
                }
            }
            s.consent.initialised = true;
            drop(s);
            for (k, v, line, reset) in &wanted {
                self.apply_consent_value(k, (!reset).then_some(v), src, *line);
            }
            return;
        }
        for k in CONSENT_KEYS {
            let want = wanted.iter().find(|w| w.0 == k);
            let (approved, pending_req) = {
                let s = self.settings.locked();
                (
                    s.consent.approved.get(k).cloned().or_else(|| s.get(k)),
                    s.consent
                        .pending
                        .get(k)
                        .map(|p| (p.value.clone(), p.request.clone())),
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
                        .insert(k.to_owned(), (src.to_owned(), *line));
                }
                continue;
            }
            if self.settings.locked().consent.denied.get(k) == Some(value) {
                continue;
            }
            if pending_req.as_ref().is_some_and(|p| &p.0 == value) {
                continue;
            }
            self.consent_drop(k, pending_req.map(|p| p.1), false);
            self.consent_hold(k, value, *reset, src, *line, approved.as_ref());
        }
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
        if let Some(id) = request {
            let _ = self.call(
                "request.cancel",
                json!({"id": id, "reason": "file changed"}),
            );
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
    /// Only reached from an answered request, from adoption, or from a person's own call.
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
                    v.clone()
                }
                None => {
                    s.values.remove(key);
                    (d.default)()
                }
            };
            s.consent.approved.insert(key.to_owned(), now);
            s.consent.denied.remove(key);
            s.consent.pending.remove(key);
            s.save()
        };
        let _ = self.acknowledge_settings(seq);
        match value {
            Some(v) => {
                self.sx
                    .config_keys
                    .locked()
                    .insert(key.to_owned(), (src.to_owned(), line));
                self.emit(
                    "settings.changed",
                    json!({"key": key, "value": v, "scope": "shared", "client": null}),
                );
            }
            None => {
                self.sx.config_keys.locked().remove(key);
                self.emit(
                    "settings.changed",
                    json!({"key": key, "reset": true, "client": null}),
                );
            }
        }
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
            let _ = self.call("request.cancel", json!({"id": id, "reason": "superseded"}));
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
            out.push(json!({"line": p.line, "field": k, "source": src(p), "held": "approval",
                "request": p.request,
                "message": format!("held for approval: the config file sets \u{201c}{label}\u{201d} to {}; the current value stays until it is approved (request {})",
                    if p.reset { "its default".to_owned() } else { shown(&p.value) }, p.request)}));
        }
        for (k, v) in &s.consent.denied {
            let (label, _) = label_of(k);
            out.push(json!({"line": 0, "field": k, "source": "", "held": "declined",
                "message": format!("not applied: you kept the current \u{201c}{label}\u{201d}; the config file says {} (change the file, or set it in Seyal)", shown(v))}));
        }
        out
    }

    /// For `config.check`: the consent keys in `values` that differ from the approved value.
    pub(crate) fn consent_preview(&self, values: &BTreeMap<String, (Value, usize)>) -> Vec<Value> {
        let s = self.settings.locked();
        let mut out = vec![];
        for k in CONSENT_KEYS {
            let Some((v, line)) = values.get(k) else {
                continue;
            };
            let current = s.consent.approved.get(k).cloned().or_else(|| s.get(k));
            if s.consent.initialised && current.as_ref() != Some(v) {
                let state = if s.consent.pending.contains_key(k) {
                    "held for approval"
                } else if s.consent.denied.get(k) == Some(v) {
                    "declined"
                } else {
                    "would be held for approval"
                };
                out.push(
                    json!({"key": k, "value": v, "line": line, "current": current, "state": state}),
                );
            }
        }
        out
    }
}
