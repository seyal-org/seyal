//! The local record of remote activity (CONN-006, #451): one JSON line per remote action call in
//! `remote-activity.jsonl` in the state directory, private to the user (0600 in the private state
//! directory), never sent anywhere. A record holds who asked (the person, or the agent's grant),
//! the host, the exact command, API method or transfer paths (credential-shaped text masked), the
//! outcome, bytes for copies and the idempotency key. It never holds command output or what is
//! typed in a pane.
//!
//! Recorded at the remote action dispatch, so each call of a listed action writes exactly one
//! record, including calls another action makes for its caller (`files.list` with a host reaching
//! `host.api`). Bounded by `remote.activity_max_bytes` and `remote.activity_max_days`: a write that
//! would pass either compacts the file first, dropping the oldest entries. Lines that cannot be
//! read (a tail cut by a crash, damage) are skipped, counted and reported by the list and export
//! actions; the readable entries are kept, and the next write starts on a fresh line.

use std::{
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::Mutex,
};

use serde_json::{Value, json};

use crate::proto::ErrorBody;
use crate::remote::quote;
use crate::runtime::{CallResult, Runtime, err};

pub(crate) const FILE: &str = "remote-activity.jsonl";
pub(crate) const DEFAULT_MAX_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const DEFAULT_MAX_DAYS: u64 = 90;
/// Longest command text kept in one record (characters); longer text is cut and marked.
const MAX_COMMAND: usize = 4096;
/// Longest id, host or idempotency key kept in one record (characters), cut and marked.
const MAX_FIELD: usize = 256;
/// Entries per list reply stay under this many bytes (a listing reply is 512 KiB).
const LIST_PAGE: usize = 384 * 1024;
/// Largest file read back (the setting's ceiling plus slack for a write in progress).
const MAX_FILE: u64 = 65 * 1024 * 1024;
/// JSON Lines per export page stay under this many bytes (a control reply is 64 KiB).
const EXPORT_PAGE: usize = 48 * 1024;
const DAY_MS: u64 = 86_400_000;
// An export page and its reply envelope fit a control reply.
const _: () = assert!(EXPORT_PAGE + 1024 < seyal_protocol::limits::CONTROL_FRAME_BYTES);

/// One writer at a time, in this process.
static WRITE: Mutex<()> = Mutex::new(());
/// The last write's failure, reported by the list action until a write succeeds.
static WRITE_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// The actions that are recorded.
pub(crate) fn recorded(m: &str) -> bool {
    matches!(
        m,
        "host.exec"
            | "host.api"
            | "host.check"
            | "host.ports"
            | "host.copy_to"
            | "host.copy_from"
            | "forward.open"
            | "forward.socket"
            | "forward.close"
            | "remote.open_session"
            | "remote.open_typed"
            | "remote.reopen_session"
            | "remote.exec"
            | "remote.read_file"
            | "remote.write_file"
            | "remote.session"
            | "kube.namespaces"
            | "kube.pods"
            | "kube.exec_pane"
            | "kube.logs_pane"
            | "kube.port_forward"
    )
}

/// Whether this call is recorded: the listed actions always, and `host.install_key` only when it
/// is confirmed (the preview contacts nothing).
pub(crate) fn recorded_call(m: &str, p: &Value) -> bool {
    recorded(m) || (m == "host.install_key" && p["confirm"] == true)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn text(p: &Value, k: &str) -> String {
    p[k].as_str().unwrap_or("").to_string()
}

/// The exact command, API method or transfer for one call, before masking.
/// A record as it is read: one written before passwords were masked in it is masked now.
fn masked_user_info(mut record: Value) -> Value {
    for field in record.as_object_mut().into_iter().flatten() {
        if let Some(text) = field.1.as_str() {
            *field.1 = Value::String(crate::redact::mask_user_info(text));
        }
    }
    record
}

fn command_of(m: &str, p: &Value, prof: Option<&super::profile::Profile>) -> String {
    match m {
        "host.exec" | "remote.exec" => text(p, "command"),
        "host.api" => {
            let params = if p["params"].is_null() {
                "{}".to_string()
            } else {
                p["params"].to_string()
            };
            match p["forward_id"].as_str() {
                Some(f) => format!("{} {params} (over forwarded socket {f})", text(p, "method")),
                None => format!("seyalctl {} {}", quote(&text(p, "method")), quote(&params)),
            }
        }
        "host.check" => super::census::CHECK_PROBE.to_string(),
        "host.ports" => super::ports::DISCOVER_CMD.to_string(),
        "host.copy_to" => format!(
            "upload {} -> {}",
            text(p, "local_path"),
            text(p, "remote_path")
        ),
        "host.copy_from" => format!(
            "download {} -> {}",
            text(p, "remote_path"),
            text(p, "local_path")
        ),
        "forward.open" => {
            // A saved rule is opened by `rule_id`: describe the forward the rule makes.
            let rule = prof
                .zip(p["rule_id"].as_str())
                .and_then(|(x, id)| x.forward_rules.iter().find(|r| r.id == id));
            let (kind, listen, target_host, target_port, expose) = match rule {
                Some(r) => (
                    r.kind.word(),
                    json!(r.listen_port),
                    r.target_host.clone().unwrap_or_else(|| "127.0.0.1".into()),
                    json!(r.target_port),
                    r.expose,
                ),
                None => (
                    p["direction"].as_str().unwrap_or("local"),
                    p["listen_port"].clone(),
                    p["target_host"].as_str().unwrap_or("127.0.0.1").to_owned(),
                    p["target_port"].clone(),
                    p["expose"] == true,
                ),
            };
            let flag = super::forward::flag(kind);
            let exposed = if expose { " (exposed)" } else { "" };
            if kind == "dynamic" {
                // SOCKS: no target, the connection leaves from the host.
                let bind = if expose { "0.0.0.0" } else { "127.0.0.1" };
                format!("{flag} {bind}:{listen}{exposed}")
            } else {
                format!("{flag} {listen}:{target_host}:{target_port}{exposed}")
            }
        }
        "forward.socket" => format!("-L <private socket>:{}", text(p, "remote_socket")),
        "forward.close" => format!("cancel {}", text(p, "forward_id")),
        "remote.open_session" | "remote.reopen_session" => prof
            .map(|x| super::ssh::pane_argv(x).join(" "))
            .unwrap_or_else(|| "interactive ssh session".into()),
        // What was typed is never recorded from here: a call that ran records `typed_line`.
        "remote.open_typed" => "interactive ssh session".into(),
        "remote.session" => crate::remote::session_argv(&text(p, "host"))
            .map(|a| a.join(" "))
            .unwrap_or_else(|_| "interactive ssh session".into()),
        "remote.read_file" => format!(
            "head -c {} -- {}",
            crate::remote::MAX_READ + 1,
            quote(&text(p, "path"))
        ),
        "remote.write_file" => {
            let q = quote(&text(p, "path"));
            format!("t=$(mktemp {q}.XXXXXX) && cat > \"$t\" && mv -f \"$t\" {q}")
        }
        _ => String::new(),
    }
}

/// The record of a typed line that ran: only what was read back from it, never its own words,
/// so no option value or remote command can slip past masking.
fn typed_line(line: &str) -> String {
    let Ok(a) = super::ssh_text::parse(line) else {
        return "interactive ssh session".into();
    };
    let base = |file: &str| {
        Path::new(file)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    };
    let mut words = vec!["ssh".to_owned()];
    for (flag, value) in [
        ("-p", a.port.map(|p| p.to_string())),
        ("-J", a.jump.clone()),
        ("-i", a.identity_file.as_deref().and_then(base)),
        ("-F", a.config_file.as_deref().and_then(base)),
    ] {
        if let Some(value) = value {
            words.extend([flag.to_owned(), value]);
        }
    }
    words.push(match &a.user {
        Some(user) => format!("{user}@{}", a.host),
        None => a.host.clone(),
    });
    let line = super::ssh_text::masked(words.iter().map(String::as_str));
    let more: Vec<&str> = [
        (a.other_count > 0, "other options"),
        (a.remote_command, "a remote command"),
    ]
    .into_iter()
    .filter_map(|(present, what)| present.then_some(what))
    .collect();
    if more.is_empty() {
        line
    } else {
        format!("{line} ({})", more.join(", "))
    }
}

fn outcome_of(m: &str, r: &CallResult) -> Value {
    match r {
        Ok(v) if m == "host.install_key" && v.get("status").is_none() => {
            // This action returns when its pane is opened. The command's exit
            // is not available at this call boundary.
            json!({"started": true, "outcome_tracked": false})
        }
        Ok(v) if v.get("status").is_some() => json!({"status": v["status"]}),
        Ok(_) => json!({"ok": true}),
        Err(e) if e.code == "outcome_uncertain" => json!({"uncertain": true, "error": e.code}),
        Err(e) => json!({"error": e.code}),
    }
}

fn bytes_of(m: &str, p: &Value, r: &CallResult) -> Option<u64> {
    match (m, r) {
        ("host.copy_to" | "host.copy_from", Ok(v)) => v["bytes"].as_u64(),
        ("remote.write_file", Ok(_)) => p["text"].as_str().map(|t| t.len() as u64),
        ("remote.read_file", Ok(v)) => v["text"].as_str().map(|t| t.len() as u64),
        _ => None,
    }
}

/// Who asked, as the record names them.
fn caller_of() -> Value {
    if let Some(g) = crate::grant_work::grant_ended() {
        return json!({"kind": "system", "reason": "grant_ended", "grant": g});
    }
    match crate::access::ambient() {
        Some(c) if c.token.is_some() => json!({"kind": "agent", "grant": c.token}),
        Some(c) if c.remote_grant.is_some() => json!({"kind": "remote_grant"}),
        Some(c) if c.approved_for.is_some() => {
            json!({"kind": "person", "approved_for": c.approved_for})
        }
        _ => json!({"kind": "person"}),
    }
}

/// The last record's `seq` in the file, read from its tail (0 when none can be read).
fn last_seq(path: &Path) -> u64 {
    let Ok(mut f) = std::fs::File::open(path) else {
        return 0;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(64 * 1024);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut buf).is_err() {
        return 0;
    }
    String::from_utf8_lossy(&buf)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| v["seq"].as_u64())
        // A damaged tail longer than the window: the readable records still number the next.
        .unwrap_or_else(|| {
            read_all(path)
                .map(|(good, _)| {
                    good.iter()
                        .filter_map(|v| v["seq"].as_u64())
                        .max()
                        .unwrap_or(0)
                })
                .unwrap_or(0)
        })
}

/// The readable records of the file, oldest first, and the count of lines that were not.
pub(crate) fn read_all(path: &Path) -> std::io::Result<(Vec<Value>, usize)> {
    let bytes = match crate::private::read_bounded(path, MAX_FILE) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(e) => return Err(e),
    };
    let mut good = Vec::new();
    let mut damaged = 0;
    for line in bytes.split(|b| *b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<Value>(line) {
            Ok(v) if v["time_ms"].is_u64() && v["action"].is_string() => good.push(v),
            _ => damaged += 1,
        }
    }
    Ok((good, damaged))
}

/// `s` cut to `max` characters, marked when cut.
fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect::<String>() + " [cut]"
}

/// The bytes `v` takes once its JSON line is itself a JSON string in a reply.
fn reply_bytes(v: &Value) -> usize {
    serde_json::to_string(&Value::String(v.to_string()))
        .map(|s| s.len())
        .unwrap_or(usize::MAX)
}

/// Rewrites the file with only the records newer than `cutoff_ms`, dropping the oldest until the
/// rest fit in `budget` bytes. Unreadable lines are dropped too.
fn compact(path: &Path, budget: u64, cutoff_ms: u64) -> std::io::Result<()> {
    let (good, _) = read_all(path)?;
    let lines: Vec<String> = good
        .iter()
        .filter(|v| v["time_ms"].as_u64().unwrap_or(0) >= cutoff_ms)
        .map(|v| v.to_string() + "\n")
        .collect();
    let mut total: u64 = lines.iter().map(|l| l.len() as u64).sum();
    let mut start = 0;
    while total > budget && start < lines.len() {
        total -= lines[start].len() as u64;
        start += 1;
    }
    crate::private::write_durable_mode(path, lines[start..].concat().as_bytes(), 0o600)
}

/// Whether the oldest record is older than `cutoff_ms`.
fn oldest_before(path: &Path, cutoff_ms: u64) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = vec![0u8; MAX_COMMAND * 2 + 1024];
    let n = f.read(&mut buf).unwrap_or(0);
    let first = buf[..n].split(|b| *b == b'\n').next().unwrap_or(&[]);
    serde_json::from_slice::<Value>(first)
        .ok()
        .and_then(|v| v["time_ms"].as_u64())
        .is_some_and(|t| t < cutoff_ms)
}

fn append(path: &Path, rec: &mut Value, max_bytes: u64, max_days: u64) -> std::io::Result<()> {
    rec["seq"] = json!(last_seq(path) + 1);
    let line = rec.to_string() + "\n";
    let cutoff = now_ms().saturating_sub(max_days.saturating_mul(DAY_MS));
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if len + line.len() as u64 > max_bytes || oldest_before(path, cutoff) {
        compact(
            path,
            (max_bytes * 3 / 4).saturating_sub(line.len() as u64),
            cutoff,
        )?;
    }
    // The data directory is made by the first thing saved in it, which may be this record (a
    // remote call with no host saved yet).
    if let Some(dir) = path.parent() {
        crate::private::create_dir(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    let len = f.metadata()?.len();
    let mut out = Vec::with_capacity(line.len() + 1);
    if len > 0 {
        // A tail cut by a crash has no line end: start this record on a line of its own.
        let mut last = [0u8; 1];
        let mut r = std::fs::File::open(path)?;
        r.seek(SeekFrom::Start(len - 1))?;
        r.read_exact(&mut last)?;
        if last[0] != b'\n' {
            out.push(b'\n');
        }
    }
    out.extend_from_slice(line.as_bytes());
    f.write_all(&out)
}

impl Runtime {
    fn activity_path(&self) -> Option<std::path::PathBuf> {
        self.rx().dir.as_ref().map(|d| d.join(FILE))
    }

    fn activity_limits(&self) -> (u64, u64) {
        (
            self.setting_u64("remote.activity_max_bytes", DEFAULT_MAX_BYTES),
            self.setting_u64("remote.activity_max_days", DEFAULT_MAX_DAYS),
        )
    }

    /// The host a call names, looked up before it runs (`forward.close` names a forward).
    pub(crate) fn audit_host(&self, m: &str, p: &Value) -> Option<String> {
        if m == "forward.close" {
            let id = p["forward_id"].as_str()?;
            return crate::sync::LockExt::locked(&self.rx().fwd)
                .items
                .iter()
                .find(|x| x.id == id)
                .map(|x| x.host_id.clone());
        }
        if m == "remote.reopen_session" {
            let pane = p["pane"].as_str()?;
            let session = self
                .model
                .locked()
                .panes
                .iter()
                .find(|x| x.id == pane)?
                .session
                .clone();
            return self.remote_origin(&session);
        }
        p["host_id"].as_str().map(str::to_string)
    }

    /// Writes the one record of a finished call of a recorded action. A failure to write is kept
    /// and reported by `activity.remote_list`; it never changes the call's own answer.
    pub(crate) fn audit_remote(&self, m: &str, p: &Value, host: Option<String>, r: &CallResult) {
        self.audit_remote_command(m, p, host, r, None);
    }

    /// As `audit_remote`, with the exact command given by a caller that already knows it (the
    /// Kubernetes actions build theirs themselves).
    pub(crate) fn audit_remote_command(
        &self,
        m: &str,
        p: &Value,
        host: Option<String>,
        r: &CallResult,
        command: Option<String>,
    ) {
        // Going to a pane that runs it already started no ssh.
        let went =
            m == "remote.open_typed" && r.as_ref().is_ok_and(|v| v.get("existing").is_some());
        if !recorded_call(m, p) || (m == "host.install_key" && r.is_err()) || went {
            // A refused install_key opened no pane and touched no host: nothing to record.
            return;
        }
        let Some(path) = self.activity_path() else {
            return;
        };
        let prof = host.as_deref().and_then(|h| self.host(h).ok());
        let text = match (command, m, r) {
            (Some(command), _, _) => command,
            // Read only for a call that ran: a refused one records no text and learns nothing
            // about an id.
            (None, "remote.open_typed", Ok(_)) if p["typed_id"].is_string() => {
                self.typed_command(&text(p, "typed_id"))
            }
            (None, "remote.open_typed", Ok(_)) => typed_line(&text(p, "text")),
            // The command was built (and shown) by the action itself, with the key's fingerprint.
            (None, "host.install_key", Ok(v)) => {
                v["command"].as_str().unwrap_or_default().to_string()
            }
            _ => command_of(m, p, prof.as_ref()),
        };
        let command = cut(&self.scrub_text(&text), MAX_COMMAND);
        let mut rec = json!({
            "time_ms": now_ms(),
            "action": m,
            "caller": caller_of(),
            "command": command,
            "outcome": outcome_of(m, r),
        });
        if let Some(h) = &host {
            // As given by the caller, so masked like the command: an unknown id is still recorded.
            rec["host_id"] = json!(cut(&self.scrub_text(h), MAX_FIELD));
        }
        if let Some(x) = &prof {
            rec["host_label"] = json!(cut(&x.label, MAX_FIELD));
        }
        if m.starts_with("kube.") {
            // The cluster a pod action named (the context), and the namespace it used.
            if let Some(c) = p["context"].as_str() {
                rec["context"] = json!(cut(&self.scrub_text(c), MAX_FIELD));
            }
            let ns = r
                .as_ref()
                .ok()
                .and_then(|v| v["namespace"].as_str())
                .or(p["namespace"].as_str());
            if let Some(n) = ns {
                rec["namespace"] = json!(cut(&self.scrub_text(n), MAX_FIELD));
            }
        }
        if let Some(t) = p["host"].as_str().filter(|_| m.starts_with("remote.")) {
            rec["host"] = json!(cut(&self.scrub_text(t), MAX_FIELD));
        }
        if let (true, Ok(v)) = (m == "remote.open_typed", r)
            && let Some(display) = v["display"].as_str()
        {
            rec["host"] = json!(cut(&self.scrub_text(display), MAX_FIELD));
        }
        if let (true, Ok(v)) = (m == "host.install_key", r)
            && let Some(fp) = v["fingerprint"].as_str()
        {
            rec["fingerprint"] = json!(cut(fp, MAX_FIELD));
        }
        if let Some(b) = bytes_of(m, p, r) {
            rec["bytes"] = json!(b);
        }
        if let Some(k) = p["idempotency_key"].as_str() {
            rec["idempotency_key"] = json!(cut(&self.scrub_text(k), MAX_FIELD));
        }
        let (max_bytes, max_days) = self.activity_limits();
        let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let res = append(&path, &mut rec, max_bytes, max_days);
        *WRITE_ERROR.lock().unwrap_or_else(|e| e.into_inner()) =
            res.err().map(|e| format!("{:?}", e.kind()));
    }

    /// The records this caller may see, after the filters of `p`, oldest first.
    fn activity_select(&self, p: &Value) -> Result<(Vec<Value>, usize), ErrorBody> {
        // Untargeted (`untargeted.rs`): a target-restricted caller never gets here.
        let want_host = p["host_id"].as_str();
        let Some(path) = self.activity_path() else {
            return Ok((Vec::new(), 0));
        };
        let (all, damaged) = read_all(&path).map_err(|e| err("io", e.to_string()))?;
        let (_, max_days) = self.activity_limits();
        let cutoff = now_ms().saturating_sub(max_days.saturating_mul(DAY_MS));
        let since = p["since"].as_u64().unwrap_or(0).max(cutoff);
        let who = p["caller"].as_str();
        let picked = all
            .into_iter()
            .filter(|v| v["time_ms"].as_u64().unwrap_or(0) >= since)
            .filter(|v| want_host.is_none_or(|h| v["host_id"] == h))
            .filter(|v| match who {
                None => true,
                Some("person") => v["caller"]["kind"] == "person",
                Some("agent") => v["caller"]["kind"] == "agent",
                Some(g) => v["caller"]["grant"] == g || v["caller"]["approved_for"] == g,
            })
            .map(|mut v| {
                // Before launch outcomes were recorded as {ok:true}. They
                // describe the same launch-only call, not a completed install.
                if v["action"] == "host.install_key"
                    && v["outcome"]["ok"] == true
                    && v["outcome"]["status"].is_null()
                    && v["outcome"]["error"].is_null()
                    && v["outcome"]["uncertain"] != true
                {
                    v["outcome"] = json!({"started": true, "outcome_tracked": false});
                }
                masked_user_info(v)
            })
            .collect();
        Ok((picked, damaged))
    }

    pub(crate) fn activity_remote_list(&self, p: &Value) -> CallResult {
        let limit = p["limit"].as_u64().unwrap_or(100).clamp(1, 1000) as usize;
        let (picked, damaged) = self.activity_select(p)?;
        let total = picked.len();
        let mut entries: Vec<Value> = Vec::new();
        let mut size = 0;
        for e in picked.into_iter().rev().take(limit) {
            size += e.to_string().len();
            if size > LIST_PAGE && !entries.is_empty() {
                break;
            }
            entries.push(e);
        }
        let mut v = json!({"entries": entries, "total": total, "damaged": damaged});
        if damaged > 0 {
            v["note"] = json!(format!(
                "{damaged} line(s) of the record could not be read (a cut tail or damage) and were skipped; the readable entries are shown"
            ));
        }
        if let Some(e) = WRITE_ERROR
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            v["write_error"] = json!(e);
        }
        Ok(v)
    }

    pub(crate) fn activity_remote_export(&self, p: &Value) -> CallResult {
        let after = p["after"].as_u64().unwrap_or(0);
        let (picked, damaged) = self.activity_select(p)?;
        let mut jsonl = String::new();
        // What the page takes inside the reply, where every quote and backslash is escaped again.
        let mut size = 0;
        let mut count = 0;
        let mut next = Value::Null;
        let mut last = Value::Null;
        for v in picked
            .iter()
            .filter(|v| v["seq"].as_u64().unwrap_or(0) > after)
        {
            let line = v.to_string() + "\n";
            let bytes = reply_bytes(v);
            if size + bytes > EXPORT_PAGE && count > 0 {
                // More remains: the next page starts after the last record of this one.
                next = last;
                break;
            }
            jsonl.push_str(&line);
            size += bytes;
            last = v["seq"].clone();
            count += 1;
        }
        Ok(json!({"jsonl": jsonl, "count": count, "next": next, "damaged": damaged}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        crate::test_support::unique_dir(&format!("audit-{name}"))
    }

    fn rec(t: u64) -> Value {
        json!({"time_ms": t, "action": "host.exec", "caller": {"kind": "person"}, "command": "x".repeat(100), "outcome": {"status": 0}})
    }

    #[test]
    fn key_install_success_records_started_not_completed() {
        let outcome = outcome_of(
            "host.install_key",
            &Ok(json!({"session": "s1", "pane": "p1"})),
        );
        assert_eq!(outcome, json!({"started": true, "outcome_tracked": false}));
    }

    #[test]
    fn key_install_status_is_preserved_when_authoritatively_available() {
        let outcome = outcome_of(
            "host.install_key",
            &Ok(json!({"status": 0, "session": "s1"})),
        );
        assert_eq!(outcome, json!({"status": 0}));
    }

    #[test]
    fn a_cut_tail_is_skipped_reported_and_the_next_record_starts_a_new_line() {
        let p = dir("tail").join(FILE);
        let now = now_ms();
        append(&p, &mut rec(now), 1 << 20, 90).unwrap();
        // A crash in the middle of a write.
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"{\"time_ms\": 12, \"act").unwrap();
        let (good, damaged) = read_all(&p).unwrap();
        assert_eq!((good.len(), damaged), (1, 1));
        append(&p, &mut rec(now), 1 << 20, 90).unwrap();
        let (good, damaged) = read_all(&p).unwrap();
        assert_eq!(
            (good.len(), damaged),
            (2, 1),
            "the readable entries are kept"
        );
        assert_eq!(good[1]["seq"], 2);
    }

    #[test]
    fn the_first_record_makes_its_directory() {
        let p = dir("first").join("not-yet").join(FILE);
        assert!(!p.parent().unwrap().exists());
        let mut rec = json!({"time_ms": now_ms(), "action": "remote.exec", "command": "id"});
        append(&p, &mut rec, 1 << 20, 90).unwrap();
        let (good, damaged) = read_all(&p).unwrap();
        assert_eq!((good.len(), damaged), (1, 0));
        assert_eq!(good[0]["seq"], 1);
    }

    #[test]
    fn limits_drop_the_oldest_first() {
        let p = dir("limits").join(FILE);
        let now = now_ms();
        for i in 0..50 {
            append(&p, &mut rec(now + i), 4096, 90).unwrap();
        }
        let size = std::fs::metadata(&p).unwrap().len();
        assert!(size <= 4096, "{size}");
        let (good, _) = read_all(&p).unwrap();
        assert!(good.len() < 50 && good.len() > 5);
        assert_eq!(good.last().unwrap()["seq"], 50, "the newest is kept");
        // Age: a record past the limit goes at the next write.
        let q = dir("age").join(FILE);
        append(&q, &mut rec(now - 3 * DAY_MS), 1 << 20, 90).unwrap();
        append(&q, &mut rec(now), 1 << 20, 2).unwrap();
        let (good, _) = read_all(&q).unwrap();
        assert_eq!(good.len(), 1);
        assert_eq!(good[0]["time_ms"], now);
    }

    #[test]
    fn the_largest_record_fits_one_export_reply() {
        // Every character of the command and the fields escapes twice in the worst case.
        let worst = "\u{1}\"".repeat(MAX_COMMAND / 2);
        let f = "\"".repeat(MAX_FIELD * 2);
        let rec = json!({"time_ms": 1u64, "seq": 1u64, "action": "host.api",
            "caller": {"kind": "agent", "grant": cut(&f, MAX_FIELD)}, "command": cut(&worst, MAX_COMMAND),
            "host_id": cut(&f, MAX_FIELD), "host_label": cut(&f, MAX_FIELD), "idempotency_key": cut(&f, MAX_FIELD),
            "outcome": {"error": "outcome_uncertain", "uncertain": true}, "bytes": u64::MAX});
        let page = reply_bytes(&rec) + 512;
        assert!(page <= EXPORT_PAGE, "{page}");
    }

    #[test]
    fn commands_are_described_exactly() {
        assert_eq!(
            command_of("host.api", &json!({"method": "core.info"}), None),
            "seyalctl 'core.info' '{}'"
        );
        assert_eq!(
            command_of(
                "forward.open",
                &json!({"direction": "local", "listen_port": 4300, "target_port": 3000}),
                None
            ),
            "-L 4300:127.0.0.1:3000"
        );
        assert_eq!(
            command_of(
                "forward.open",
                &json!({"direction": "dynamic", "listen_port": 1080}),
                None
            ),
            "-D 127.0.0.1:1080"
        );
        // A saved rule is opened by its id; the record describes the forward the rule makes.
        let mut prof = crate::remote::profile::Profile::default();
        prof.forward_rules
            .push(crate::remote::forward_rules::ForwardRule {
                id: "r1".into(),
                kind: crate::remote::forward::Kind::Local,
                listen_port: 8080,
                target_host: Some("db".into()),
                target_port: Some(5432),
                label: None,
                auto_start: false,
                expose: false,
            });
        assert_eq!(
            command_of("forward.open", &json!({"rule_id": "r1"}), Some(&prof)),
            "-L 8080:db:5432"
        );
        assert_eq!(
            command_of("remote.read_file", &json!({"path": "/etc/hosts"}), None),
            "head -c 8388609 -- '/etc/hosts'"
        );
    }
}
