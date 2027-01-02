//! Privacy and safety controls: no telemetry, redaction config, export/delete (SEC-006),
//! clipboard policy and link validation (CORE-022), token revocation by subject (REMOTE-009).

use crate::sync::LockExt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

const MAX_PATTERNS: usize = 32;
/// Shortest accepted ASCII pattern: one to three letters would mask ordinary words everywhere.
const MIN_PATTERN: usize = 4;

/// A pattern is long enough to be a secret rather than a letter: at least [`MIN_PATTERN`]
/// characters, or any non-ASCII character (a lone `ß` or emoji does not mangle English text).
fn pattern_ok(p: &str) -> bool {
    // Something a person can see: not only whitespace, control or zero-width characters.
    let visible = p.chars().any(|c| {
        !c.is_whitespace() && !c.is_control() && !crate::runtime::scripting::is_invisible(c)
    });
    visible && (p.chars().count() >= MIN_PATTERN || !p.is_ascii())
}
const MAX_CLIPBOARD: usize = 1024 * 1024;

/// Schema of `privacy.json` (`store_schema`); schema 0 is the bare list written before it.
const STORE_SCHEMA: u32 = 1;

/// A missing configuration has no literals. A present configuration that cannot be
/// loaded (damaged and set aside, unreadable, or from a newer build) leaves the process unable to
/// qualify panic payloads for output; the store's status says which, and a frozen one is never
/// written over.
pub(crate) fn load(
    dir: Option<&std::path::Path>,
) -> (Option<Vec<String>>, crate::store_schema::StoreStatus) {
    let Some(dir) = dir else {
        return (Some(Vec::new()), Default::default());
    };
    let (list, st) = crate::store_schema::open_as::<Vec<String>>(
        &dir.join("privacy.json"),
        STORE_SCHEMA,
        &|_, p| Some(p),
    );
    let missing = st.found.is_none() && st.frozen.is_none() && st.quarantined.is_none();
    let list = match list {
        Some(l) => Some(
            l.into_iter()
                .filter(|p| !p.is_empty() && p.len() <= 128)
                .take(MAX_PATTERNS)
                .collect(),
        ),
        None if missing => Some(Vec::new()),
        None => None,
    };
    (list, st)
}

/// Checks a link for opening: only http, https and file, no control characters, bounded length.
pub(crate) fn validate_link(url: &str) -> Result<&'static str, String> {
    if url.is_empty() || url.len() > 4096 {
        return Err("link must be 1..4096 characters".into());
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("link contains whitespace or control characters".into());
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return Err("link has no scheme".into());
    };
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" => "http",
        "https" => "https",
        "file" => "file",
        other => {
            return Err(format!(
                "scheme {other:?} is not allowed (http, https, file only)"
            ));
        }
    };
    if !rest.starts_with("//") {
        return Err("link must be scheme://...".into());
    }
    if scheme != "file" && rest.trim_start_matches('/').is_empty() {
        return Err("link has no host".into());
    }
    Ok(scheme)
}

impl Runtime {
    /// The configured redaction patterns. A poisoned lock still yields the list: redaction must
    /// keep working after an unrelated panic, and no lock is held while text is processed.
    pub(crate) fn redactions(&self) -> Vec<String> {
        self.st
            .redact
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Built-in secret masking plus the configured patterns (case-insensitive, any text).
    pub fn redact_text(&self, text: &str) -> String {
        crate::runtime::scripting::mask_literals(
            &crate::redact::redact(text),
            &self.redactions(),
            "***",
        )
    }

    /// One string through the same masking as `redact_value`.
    pub(crate) fn scrub_text(&self, s: &str) -> String {
        let s = crate::redact::mask_user_info(s);
        self.redact_text(&crate::redact::scrub(&s, &[]))
    }

    /// Masks secrets in any JSON: values under secret-named keys, credential-shaped strings
    /// (`key=value`, `sk-...`, tokens, private keys) and the configured literals. Depth is
    /// bounded; nothing here can fail.
    pub(crate) fn redact_value(&self, v: &Value) -> Value {
        let literals = self.redactions();
        fn go(rt: &Runtime, literals: &[String], v: &Value, depth: usize) -> Value {
            if depth > 12 {
                return json!("[truncated]");
            }
            match v {
                Value::String(s) => {
                    // Credential shapes first, then the configured literals (masked as `***`).
                    let _ = literals;
                    json!(rt.redact_text(&crate::redact::scrub(s, &[])))
                }
                Value::Array(a) => {
                    Value::Array(a.iter().map(|x| go(rt, literals, x, depth + 1)).collect())
                }
                Value::Object(o) => Value::Object(
                    o.iter()
                        .map(|(k, x)| {
                            let nv = if crate::work::secret_key(k) && x.is_string() {
                                json!("[redacted]")
                            } else {
                                go(rt, literals, x, depth + 1)
                            };
                            (k.clone(), nv)
                        })
                        .collect(),
                ),
                other => other.clone(),
            }
        }
        go(self, &literals, v, 0)
    }

    pub(crate) fn privacy_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "privacy.config" => {
                #[derive(Deserialize)]
                struct A {
                    redact: Option<Vec<String>>,
                }
                let a: A = params(p)?;
                if let Some(list) = a.redact {
                    if list.len() > MAX_PATTERNS
                        || list.iter().any(|x| !pattern_ok(x) || x.len() > 128)
                    {
                        return Err(err(
                            "invalid_params",
                            format!(
                                "up to 32 patterns of {MIN_PATTERN}..128 characters (a shorter one would mangle ordinary text)"
                            ),
                        ));
                    }
                    // Keep concurrent updates in the same order on disk and in the live policy.
                    let mut status = self.st.redact_store.locked();
                    if let Some(d) = &self.st.dir {
                        // A file this build must not replace (newer, or unreadable): refuse
                        // rather than apply patterns that would not survive a restart.
                        if status.frozen.is_some() {
                            status.note_dropped();
                            return Err(err(
                                "store_frozen",
                                "privacy.json cannot be saved (see core.health frozen_stores); the patterns are unchanged",
                            ));
                        }
                        let r = crate::store_schema::write_value(
                            &d.join("privacy.json"),
                            STORE_SCHEMA,
                            &list,
                        );
                        status.note_write(&r);
                        // A write that landed but is not confirmed durable is in place: apply it
                        // (`core.health.write_failures` still shows it). Any other failure
                        // changes nothing and is reported.
                        if let Err(e) = r
                            && !crate::private::written_not_durable(&e)
                        {
                            return Err(err("internal", e.to_string()));
                        }
                    }
                    self.st
                        .redact_unloaded
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    crate::redact::set_panic_literals(list.clone());
                    self.history.update_redactions(|| {
                        *self.st.redact.lock().unwrap_or_else(|e| e.into_inner()) = list;
                    });
                }
                Ok(json!({"telemetry": false, "redact": self.redactions(),
                    "applies_to": ["privacy.export", "work receipts and exports through redact_text", "logs"],
                    "builtin": "key=value secrets and syt_ tokens are always masked"}))
            }
            "privacy.export" => {
                let settings = self.settings.locked().values.clone();
                // The jobs section belongs to the pack that runs jobs.
                let jobs = self
                    .packs
                    .privacy_export("jobs")
                    .unwrap_or_else(|| json!([]));
                let tokens = self.call("token.list", json!({})).unwrap_or(Value::Null);
                let out = json!({"schema": 1, "telemetry": false,
                    "settings": settings, "layout": self.model.locked().public_layout(),
                    "jobs": jobs, "tokens": tokens, "work": self.work().locked().export(),
                    "keybindings": self.st.keys.lock().unwrap_or_else(|e| e.into_inner()).export(&self.key_prefixes())});
                Ok(self.redact_value(&out))
            }
            "privacy.delete" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct A {
                    what: Vec<String>,
                    confirm: Option<String>,
                    run_digest: Option<String>,
                    #[serde(default)]
                    agent_tasks: bool,
                }
                let a: A = params(p)?;
                if a.confirm.as_deref() != Some("delete") {
                    return Err(err(
                        "confirm_required",
                        "this deletes stored data; repeat with confirm:\"delete\"",
                    ));
                }
                if a.agent_tasks {
                    if !a.what.is_empty() || a.run_digest.is_some() {
                        return Err(err(
                            "invalid_params",
                            "Teamwork task erasure requires what:[] and cannot be mixed with other data",
                        ));
                    }
                    self.require_run_owner()?;
                    let Some(problems) = self.packs.privacy_delete(self, "agent_tasks") else {
                        return Err(err("unavailable", "Teamwork task erasure is unavailable"));
                    };
                    if !problems.is_empty() {
                        return Ok(
                            json!({"deleted":[],"failed":[{"what":"agent_tasks","problems":problems}],"complete":false}),
                        );
                    }
                    if let Some(dir) = &self.st.dir {
                        let runs = dir.join("runs");
                        match std::fs::symlink_metadata(&runs) {
                            Ok(metadata)
                                if metadata.is_dir() && !metadata.file_type().is_symlink() =>
                            {
                                if let Err(e) =
                                    crate::private::remove_copies(&runs.join("tasks.jsonl"))
                                {
                                    return Ok(
                                        json!({"deleted":[],"failed":[{"what":"agent_tasks","problems":[format!("task journal backups could not be removed ({:?})", e.kind())]}],"complete":false}),
                                    );
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Ok(_) => {
                                return Ok(
                                    json!({"deleted":[],"failed":[{"what":"agent_tasks","problems":["task journal directory is not a private directory"]}],"complete":false}),
                                );
                            }
                            Err(e) => {
                                return Ok(
                                    json!({"deleted":[],"failed":[{"what":"agent_tasks","problems":[format!("task journal backups could not be checked ({:?})", e.kind())]}],"complete":false}),
                                );
                            }
                        }
                    }
                    return Ok(
                        json!({"deleted":["agent_tasks"],"failed":[],"complete":true,
                        "retained":"opaque request replay receipts"}),
                    );
                }
                // Refuse before deleting anything: a request that includes a step this caller may
                // not take changes nothing, and the reply says why.
                if a.run_digest.is_some() {
                    if !a.what.is_empty() {
                        return Err(err(
                            "invalid_params",
                            "run history deletion requires what:[] and cannot be mixed with other data",
                        ));
                    }
                    self.require_run_owner()?;
                    let digest = a.run_digest.as_deref().unwrap_or_default();
                    let result =
                        self.run_call("run.prune", &json!({"all":true,"digest":digest}))?;
                    return Ok(
                        json!({"deleted":["runs"],"failed":[],"complete":true,"pruned":result,
                        "retained":"live and pinned runs, task and approval records, worktrees and branches"}),
                    );
                }
                if a.what.iter().any(|w| w == "runs") {
                    return Err(err(
                        "invalid_params",
                        "run history deletion uses what:[] with a reviewed run_digest",
                    ));
                }
                if a.what.iter().any(|w| w == "timeline") {
                    self.require_person_for_timeline()?;
                }
                if a.what.iter().any(|w| w == "settings") {
                    self.require_consent_for_stored_settings()?;
                }
                if a.what.iter().any(|w| w == "layout") {
                    self.refuse_layout_if_handed_off()?;
                }
                if a.what.iter().any(|w| w == "tokens") {
                    self.tokens().refuse_if_handed_off()?;
                }
                let mut done = vec![];
                let mut failed: Vec<Value> = vec![];
                for w in &a.what {
                    // A step that could not remove something says so; it is never counted as done.
                    let mut problems: Vec<String> = vec![];
                    match w.as_str() {
                        "settings" => {
                            let mut s = self.settings.locked();
                            s.values.clear();
                            s.save();
                            if let Some(f) = s.file.clone()
                                && let Err(e) = crate::private::remove_copies(&f)
                            {
                                problems.push(format!(
                                    "settings: a backup copy could not be removed ({:?})",
                                    e.kind()
                                ));
                            }
                            if let Some(why) = &s.store.frozen {
                                problems.push(format!(
                                    "settings: store frozen ({}); the file is unchanged until restart",
                                    crate::store_schema::frozen_reason_code(why)
                                ));
                            }
                        }
                        "layout" => {
                            // Messages that wait for agents that the layout brought back.
                            problems.extend(self.erase_waiting());
                            // Frozen first, under the layout write lock (see `core.stop discard`).
                            let _writes = self.save_written.locked();
                            self.refuse_layout_if_handed_off()?;
                            self.st.persist.locked().frozen = Some("deleted".into());
                            if let Err(error) = self.delete_saved_program_recovery() {
                                problems.push(format!(
                                    "layout: recovery choices could not be removed ({:?})",
                                    error.kind()
                                ));
                            }
                            if let Some(f) = &self.state_file {
                                let _ = std::fs::remove_file(f);
                                // Its backups, set-aside copies and last-good snapshot too.
                                if let Err(e) = crate::private::remove_copies(f) {
                                    problems.push(format!(
                                        "layout: a backup copy could not be removed ({:?})",
                                        e.kind()
                                    ));
                                }
                            }
                        }
                        "history" => {
                            if let Err(e) = self.delete_saved_history() {
                                problems.push(format!("history: {e}"));
                            }
                        }
                        "timeline" => self.timeline_delete()?,
                        "tokens" => {
                            self.call("token.revoke_subject", json!({"subject": "*"}))?;
                        }
                        "keybindings" => {
                            self.keys_call("keys.reset", json!({}))?;
                            if let Some(d) = &self.st.dir
                                && let Err(e) =
                                    crate::private::remove_copies(&d.join("keybindings.json"))
                            {
                                problems.push(format!(
                                    "keybindings: a backup copy could not be removed ({:?})",
                                    e.kind()
                                ));
                            }
                            if let Some(why) = &self.st.keys.locked().frozen {
                                problems.push(format!(
                                    "keybindings: store frozen ({}); the file is unchanged until restart",
                                    crate::store_schema::frozen_reason_code(why)
                                ));
                            }
                        }
                        other => match self.packs.privacy_delete(self, other) {
                            Some(more) => problems.extend(more),
                            None => {
                                return Err(err(
                                    "invalid_params",
                                    format!(
                                        "cannot delete {other:?}; use settings, layout, jobs, history, timeline, runs, tokens, keybindings, work_records, receipts, tasks, artifacts, attachments or review_comments"
                                    ),
                                ));
                            }
                        },
                    }
                    if w == "layout" {
                        // Recently Closed keeps names, folders, host labels and conversation ids of
                        // closed items: they are layout data too (no lock is held here).
                        if let Err(e) = self.closed_store.erase() {
                            problems.push(format!(
                                "layout: Recently Closed could not be removed ({:?})",
                                e.kind()
                            ));
                        }
                        self.forget_layout_edits();
                        self.emit("closed.cleared", json!({}));
                    }
                    // Deleted data is gone from disk before the reply (these two stores saved
                    // under their locks above; the writer is called here, with none held).
                    self.flush_stores();
                    // A write the disk refused leaves the data on disk: the reply says so.
                    let refused = match w.as_str() {
                        "settings" => self.settings.locked().store.write_error.clone(),
                        _ => None,
                    };
                    if let Some(kind) = refused {
                        problems.push(format!(
                            "{w}: could not be written ({kind}); the data is still on disk until a retry succeeds"
                        ));
                    }
                    if problems.is_empty() {
                        done.push(w.clone());
                    } else {
                        failed.push(json!({"what": w, "problems": problems}));
                    }
                }
                Ok(json!({"deleted": done, "failed": failed, "complete": failed.is_empty()}))
            }
            "clipboard.write" => {
                #[derive(Deserialize)]
                struct A {
                    text: String,
                    origin: Option<String>,
                }
                let a: A = params(p)?;
                if !crate::access::clipboard_allowed(&crate::access::current(), "write") {
                    return Err(err(
                        "denied",
                        "clipboard write is off for this grant; a person enables it when issuing the grant (token.issue clipboard)",
                    ));
                }
                // A grant is an agent, not the person at the keyboard: whatever origin it claims,
                // its writes are held to the remote-origin rule (clipboard.remote_write).
                let granted = crate::access::current().is_grant();
                let remote = match a.origin.as_deref().unwrap_or("local") {
                    "local" if granted => true,
                    "local" => false,
                    "remote" => true,
                    _ => return Err(err("invalid_params", "origin must be local or remote")),
                };
                self.clipboard_apply(&a.text, remote, None)
            }
            "clipboard.latest" => {
                // The text a program or an agent put here is for the person's own client to
                // place on the system clipboard; a grant never reads it back this way.
                if crate::access::current().is_grant() {
                    return Err(err(
                        "denied",
                        "the latest clipboard text is for the person's own client, not a grant",
                    ));
                }
                let text = self.st.clipboard.locked().clone();
                Ok(json!({"text": text, "bytes": text.as_ref().map_or(0, String::len)}))
            }
            "link.validate" => {
                #[derive(Deserialize)]
                struct A {
                    url: String,
                }
                let a: A = params(p)?;
                Ok(match validate_link(&a.url) {
                    Ok(s) => json!({"valid": true, "scheme": s}),
                    Err(e) => json!({"valid": false, "reason": e}),
                })
            }
            "token.revoke_subject" => {
                #[derive(Deserialize)]
                struct A {
                    subject: String,
                }
                let a: A = params(p)?;
                let mut attempts = 0_u8;
                let (ids, persisted) = loop {
                    attempts += 1;
                    let mut grant_ids = self
                        .tokens()
                        .items
                        .iter()
                        .filter(|grant| a.subject == "*" || grant.subject == a.subject)
                        .map(|grant| grant.id.clone())
                        .collect::<Vec<_>>();
                    grant_ids.sort();
                    let gates = grant_ids
                        .iter()
                        .map(|id| self.tokens().effect_gate(id))
                        .collect::<Vec<_>>();
                    let guards = gates
                        .iter()
                        .map(|gate| gate.lock().unwrap_or_else(|p| p.into_inner()))
                        .collect::<Vec<_>>();
                    let mut t = self.tokens();
                    t.refuse_if_handed_off()?;
                    let gated = grant_ids.iter().collect::<std::collections::HashSet<_>>();
                    let changed = t
                        .items
                        .iter()
                        .filter(|grant| a.subject == "*" || grant.subject == a.subject)
                        .any(|grant| !gated.contains(&grant.id));
                    if changed {
                        drop(t);
                        drop(guards);
                        if attempts == 32 {
                            return Err(err(
                                "conflict",
                                "matching grants kept changing during revocation; retry",
                            ));
                        }
                        continue;
                    }
                    let mut ids = t.revoke_subject_ids(&a.subject);
                    if a.subject == "*" {
                        ids.extend(t.remote.end_all());
                    }
                    break (ids, t.durable());
                };
                let stopped = self.stop_work_of(&ids);
                let n = ids.len();
                self.emit(
                    "token.revoked",
                    json!({"subject": a.subject, "count": n, "stopped": stopped}),
                );
                Ok(json!({"revoked": n, "stopped": stopped, "persisted": persisted}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

impl Runtime {
    /// The one clipboard policy: remote origins (including a program's OSC 52 request) are
    /// denied unless `clipboard.remote_write`; text is capped at 1 MiB.
    pub(crate) fn clipboard_apply(
        &self,
        text: &str,
        remote: bool,
        session: Option<&str>,
    ) -> CallResult {
        // The one place text reaches the clipboard: a caller holding a grant needs the write
        // direction here whatever action it came through (selection copy, copy mode, a request).
        if !crate::access::clipboard_allowed(&crate::access::current(), "write") {
            return Err(err(
                "denied",
                "clipboard write is off for this grant; a person enables it when issuing the grant (token.issue clipboard)",
            ));
        }
        let allowed = self
            .settings
            .locked()
            .get("clipboard.remote_write")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if remote && !allowed {
            self.emit(
                "clipboard.denied",
                json!({"origin": "remote", "bytes": text.len(), "session": session}),
            );
            return Err(err(
                "denied",
                "clipboard writes from a remote origin are off; set clipboard.remote_write to allow",
            ));
        }
        if text.len() > MAX_CLIPBOARD {
            return Err(err("invalid_params", "clipboard text over 1 MiB"));
        }
        *self.st.clipboard.locked() = Some(text.to_owned());
        self.emit(
            "clipboard.written",
            json!({"origin": if remote {"remote"} else {"local"}, "bytes": text.len(), "session": session}),
        );
        Ok(json!({"written": true, "bytes": text.len()}))
    }
}

#[cfg(test)]
mod tests {
    use super::validate_link;

    #[test]
    fn redaction_survives_a_poisoned_lock() {
        let rt = crate::runtime::Runtime::new();
        rt.call("privacy.config", serde_json::json!({"redact": ["hunter2"]}))
            .unwrap();
        let rt2 = rt.clone();
        let _ = std::thread::spawn(move || {
            let _g = rt2.st.redact.lock().unwrap();
            panic!("poison the redaction lock");
        })
        .join();
        assert!(rt.st.redact.is_poisoned());
        assert_eq!(rt.redact_text("my HUNTER2 here"), "my *** here");
        rt.call("privacy.config", serde_json::json!({"redact": ["xxxx"]}))
            .unwrap();
    }

    #[test]
    fn only_web_and_file_links_pass() {
        assert_eq!(validate_link("https://example.com/a?b=1"), Ok("https"));
        assert_eq!(validate_link("HTTP://x.y"), Ok("http"));
        assert_eq!(validate_link("file:///tmp/a.txt"), Ok("file"));
        for bad in [
            "javascript:alert(1)",
            "ssh://h",
            "https://",
            "example.com",
            "http://a b",
            "data:text/html,x",
            "https:/x",
            "",
        ] {
            assert!(validate_link(bad).is_err(), "{bad}");
        }
    }
}
