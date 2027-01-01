//! The `pane.report` a hook process sends for an event the daemon maps. One control frame carries
//! it: the request is measured the way the sender's own check measures it (envelope included).
//! When the payload must be cut, only what cannot change the mapped outcome is cut: a value a
//! `when` compares is never shortened, no unfinished task is dropped, and the transcript path goes
//! whole or not at all. An event that cannot be sent so is not reported.

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::HookProfile;

/// Smallest text a field is cut to while the request is still too large; below it the field goes.
const FLOOR: usize = 64;

/// Most field names taken from the daemon's answer. A valid profile names at most 577 for one
/// event (64 rules, each with a `when` field and up to 8 `failed` fields, and the transcript field).
const MAX_NEEDED: usize = 1024;

fn request(
    pane: &str,
    kind: &str,
    event: &str,
    fields: &Map<String, Value>,
    revision: Option<&str>,
) -> Value {
    let mut hook = json!({"kind": kind, "event": event, "fields": fields});
    if let Some(revision) = revision {
        hook["revision"] = json!(revision);
    }
    json!({"pane": pane, "hook": hook})
}

/// The error a report fitted against a hook profile that has since been replaced gets; the sender
/// asks for the fields again and fits the report anew.
const PROFILE_CHANGED: &str = "hook_profile_changed";

/// Most attempts `send_hook_report` makes while the profile keeps changing under it.
const PROFILE_ATTEMPTS: usize = 3;

/// Identifies `profile` as a fitted report depends on it: equal profiles, equal revisions.
pub fn profile_revision(profile: &HookProfile) -> String {
    let text = serde_json::to_string(profile).unwrap_or_default();
    crate::work::sha256_hex(text.as_bytes())[..16].to_string()
}

fn fits(report: &Value) -> bool {
    seyal_protocol::frame::check_request("pane.report", report).is_ok()
}

const RECEIPT_FIELDS: &[&str] = &[
    "cwd",
    "file",
    "tool_name",
    "tool_use_id",
    "tool_input.path",
    "push_remote",
    "push_branch",
    "push_old",
    "push_new",
];

/// The payload fields the rules of `event` read under `profile`, and the transcript path field:
/// what a report has to carry for the event to mean something.
pub fn fields_read(profile: &HookProfile, event: &str) -> Vec<String> {
    use super::HookOut::{Background, Blocked, Failed, Idle, Working};
    let mut names: Vec<String> = profile
        .transcript_field
        .iter()
        .chain(&profile.session_field)
        .cloned()
        .collect();
    if let Some(c) = &profile.correlation {
        if event == c.submit_event {
            names.extend([
                c.session_field.clone(),
                c.submit_key_field.clone(),
                c.prompt_field.clone(),
            ]);
        } else if event == c.stop_event {
            names.extend([
                c.session_field.clone(),
                c.submit_key_field.clone(),
                c.reply_field.clone(),
            ]);
        }
    }
    for rule in profile.rules.iter().filter(|r| r.event == event) {
        names.extend(rule.when.iter().map(|w| w.field.clone()));
        match &rule.out {
            Working | Background => {}
            Blocked { detail, .. } => names.extend(detail.clone()),
            Failed { fields } => names.extend(fields.iter().cloned()),
            Idle { background, reply } => {
                names.extend(background.clone());
                names.extend(reply.clone());
            }
        }
    }
    // For a metadata-only event these fields are the receipt itself. For a mapped event
    // state takes priority and the sender includes optional claims only when they fit.
    if profile
        .events
        .iter()
        .any(|declared| declared.event == event)
        && !profile.rules.iter().any(|rule| rule.event == event)
    {
        names.extend(RECEIPT_FIELDS.iter().copied().map(str::to_owned));
    }
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names
}

/// The daemon's answer to a hook's `needs` question for `event`: every field the event's rules
/// read (`needs`), those a `when` compares (`match`), and the transcript path field (`exact`).
pub fn needs_answer(profile: &HookProfile, event: &str) -> Value {
    let mut matched: Vec<&str> = Vec::new();
    for rule in profile.rules.iter().filter(|r| r.event == event) {
        if let Some(w) = &rule.when
            && !matched.contains(&w.field.as_str())
        {
            matched.push(&w.field);
        }
    }
    let mut answer = json!({
        "applied": false,
        "revision": profile_revision(profile),
        "needs": fields_read(profile, event),
        "match": matched,
        "exact": profile.transcript_field.iter().chain(&profile.session_field).collect::<Vec<_>>(),
        "digest": profile.correlation.as_ref()
            .filter(|c| c.submit_event == event)
            .map(|c| c.prompt_field.as_str()),
        "digest_envelope": profile.correlation.as_ref()
            .filter(|c| c.submit_event == event)
            .and_then(|c| c.prompt_envelope.as_deref()),
    });
    if let Some(edit) = profile.edit.as_ref().filter(|edit| edit.event == event) {
        answer["edit"] = json!(edit);
    }
    answer
}

/// What the hook process learns from `needs_answer`.
#[derive(Debug, Default, Deserialize)]
pub struct Needs {
    /// Every field the event's rules read, and the transcript field.
    #[serde(rename = "needs")]
    pub fields: Vec<String>,
    /// The fields a `when` compares. `None` from a daemon that does not say: then every needed
    /// field is treated as compared.
    #[serde(rename = "match", default)]
    pub matched: Option<Vec<String>>,
    /// Fields sent whole or not at all (the transcript path).
    #[serde(default)]
    pub exact: Vec<String>,
    /// The revision of the profile this answer comes from; a report fitted with it carries it, so
    /// Seyal can refuse it if the profile changed before it arrived. `None` from an older daemon.
    #[serde(default)]
    pub revision: Option<String>,
    /// Optional profile-declared field that must be SHA-256 digested before forwarding.
    #[serde(default)]
    pub digest: Option<String>,
    /// Optional strict wrapper parser for the digest field.
    #[serde(default)]
    pub digest_envelope: Option<String>,
    /// A successful edit event can send only its declared path.
    #[serde(default)]
    pub edit: Option<crate::agents::manifest::EditReport>,
}

/// Why a hook event was not reported. Nothing is sent rather than a report whose cut fields could
/// map to another state.
#[derive(Debug, PartialEq, Eq)]
pub enum NotReported {
    /// Not even the kind and event names fit one control frame.
    NameTooLong,
    /// The payload had to be cut and Seyal did not say which fields the event reads.
    NeedsUnknown,
    /// The values the event's rules compare and its unfinished tasks do not fit one frame.
    Oversize,
}

impl NotReported {
    pub fn message(&self) -> &'static str {
        match self {
            NotReported::NameTooLong => {
                "invalid_params: the hook kind or event name is too long to report"
            }
            NotReported::NeedsUnknown => {
                "limit: the hook payload must be cut to fit one report and Seyal did not say which fields this event reads; nothing was reported"
            }
            NotReported::Oversize => {
                "limit: the values this event's rules compare and its unfinished tasks do not fit one report; nothing was reported"
            }
        }
    }

    /// The `seyalctl` exit status: 2 for a usage error, 1 for an action error.
    pub fn exit_code(&self) -> i32 {
        match self {
            NotReported::NameTooLong => 2,
            NotReported::NeedsUnknown | NotReported::Oversize => 1,
        }
    }
}

/// How far a needed field may be cut without changing what the event maps to.
enum Cut {
    /// Shown text: halved down to `FLOOR`, then left out.
    Text,
    /// Left out whole, never shortened: a compared value that equals no configured value, the
    /// transcript path, or an empty task list.
    Whole,
    /// A task list with text left: its entries stay, their text goes (see `trim_tasks`).
    Tasks,
    /// Never changed: a compared value that may equal a configured one, or a list of emptied
    /// entries (each still an unfinished task).
    Keep,
}

fn cut_of(name: &str, value: &Value, needs: &Needs) -> Cut {
    let compared = needs
        .matched
        .as_ref()
        .is_none_or(|m| m.iter().any(|f| f == name));
    match value {
        // A list is only ever read as tasks: every entry the hook kept is unfinished work.
        Value::Array(list) if list.is_empty() => Cut::Whole,
        Value::Array(list)
            if list
                .iter()
                .any(|t| t.as_object().is_some_and(|o| !o.is_empty())) =>
        {
            Cut::Tasks
        }
        Value::Array(_) => Cut::Keep,
        Value::Bool(_) if compared => Cut::Keep,
        Value::String(text) if compared && crate::agents::manifest::when_value_ok(text) => {
            Cut::Keep
        }
        _ if compared
            || RECEIPT_FIELDS.contains(&name)
            || needs.exact.iter().any(|f| f == name) =>
        {
            Cut::Whole
        }
        _ => Cut::Text,
    }
}

fn halve(text: &mut String) {
    let mut end = text.len() / 2;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// Makes a task list smaller without dropping an entry, so the count and the background wait stay
/// what they were: first long texts are halved, then descriptions and summaries go, then each
/// entry is emptied (an entry without a status is unfinished). `false` when nothing was left.
fn trim_tasks(list: &mut [Value]) -> bool {
    let mut changed = false;
    for task in list.iter_mut().filter_map(Value::as_object_mut) {
        for key in ["description", "summary", "type"] {
            if let Some(Value::String(text)) = task.get_mut(key)
                && text.len() > FLOOR
            {
                halve(text);
                changed = true;
            }
        }
    }
    if changed {
        return true;
    }
    for task in list.iter_mut().filter_map(Value::as_object_mut) {
        changed |= task.remove("description").is_some();
        changed |= task.remove("summary").is_some();
    }
    if changed {
        return true;
    }
    for task in list.iter_mut().filter_map(Value::as_object_mut) {
        changed |= !task.is_empty();
        task.clear();
    }
    changed
}

/// Cuts the needed fields `kept` until `fits` holds, largest first, only as `Cut` allows.
/// `false` when what is left still does not fit: the event cannot be reported unchanged.
pub(super) fn fit(
    kept: &mut Map<String, Value>,
    needs: &Needs,
    fits: impl Fn(&Map<String, Value>) -> bool,
) -> bool {
    while !fits(kept) {
        let Some((name, cut)) = kept
            .iter()
            .map(|(name, value)| (name, value, cut_of(name, value, needs)))
            .filter(|(_, _, cut)| !matches!(cut, Cut::Keep))
            .max_by_key(|(_, value, _)| value.to_string().len())
            .map(|(name, _, cut)| (name.clone(), cut))
        else {
            return false;
        };
        let remove = match (cut, kept.get_mut(&name)) {
            (Cut::Text, Some(Value::String(text))) if text.len() > FLOOR => {
                halve(text);
                false
            }
            (Cut::Tasks, Some(Value::Array(list))) => {
                if !trim_tasks(list) {
                    return false;
                }
                false
            }
            _ => true,
        };
        if remove {
            kept.remove(&name);
        }
    }
    true
}

/// The report for a hook `event` of `kind` with the JSON `payload` the hook received, always
/// within one control frame. When the bounded fields (`bound_fields`) leave nothing out and fit,
/// they go as they are. Otherwise `needed` (asked for only then) says which fields the event's
/// rules read and how; they are taken from the whole payload and cut only where the cut cannot
/// change the mapped state (`fit`). The other bounded fields follow, smallest first, while they
/// fit. An error when the event cannot be reported so.
pub fn hook_report(
    pane: &str,
    kind: &str,
    event: &str,
    payload: &Value,
    needed: impl FnOnce() -> Option<Needs>,
) -> Result<Value, NotReported> {
    let (mut all, complete) = super::bounded(payload);
    let mut needed = Some(needed);
    // A rule may read a value inside an object (`error.message`), which a plain bound leaves out.
    // Only then are the names asked for, and only those values are added: nothing else of the
    // object is carried on.
    let nested = payload
        .as_object()
        .is_some_and(|fields| fields.values().any(Value::is_object));
    let early = (complete && nested).then(|| needed.take().and_then(|ask| ask()));
    if let Some(Some(known)) = &early {
        let nested_names: Vec<String> = known
            .fields
            .iter()
            .filter(|n| n.contains('.') || payload.get(n).is_some_and(Value::is_object))
            .cloned()
            .collect();
        all.extend(super::bound_named(payload, &nested_names));
    }
    if complete {
        let whole = request(pane, kind, event, &all, None);
        if fits(&whole) {
            return Ok(whole);
        }
    }
    if !fits(&request(pane, kind, event, &Map::new(), None)) {
        return Err(NotReported::NameTooLong);
    }
    let mut needs = match early {
        Some(known) => known,
        None => needed.take().and_then(|ask| ask()),
    }
    .ok_or(NotReported::NeedsUnknown)?;
    needs.fields.truncate(MAX_NEEDED);
    let revision = needs.revision.as_deref().filter(|r| r.len() <= 64);
    let mut kept = super::bound_named(payload, &needs.fields);
    if !fit(&mut kept, &needs, |m| {
        fits(&request(pane, kind, event, m, revision))
    }) {
        return Err(NotReported::Oversize);
    }
    // The daemon reads only the needed fields; a needed field cut or left out above is never put
    // back whole here.
    let mut rest: Vec<(&String, &Value)> = all
        .iter()
        .filter(|(name, _)| !needs.fields.contains(*name))
        .collect();
    rest.sort_by_key(|(name, v)| (v.to_string().len(), (*name).clone()));
    for (name, value) in rest {
        kept.insert(name.clone(), value.clone());
        if !fits(&request(pane, kind, event, &kept, revision)) {
            kept.remove(name);
        }
    }
    Ok(request(pane, kind, event, &kept, revision))
}

fn edit_request(
    pane: &str,
    kind: &str,
    event: &str,
    payload: &Value,
    needs: &Needs,
) -> Option<Value> {
    let edit = needs.edit.as_ref().filter(|edit| edit.event == event)?;
    if let Some(when) = &edit.when
        && !super::lookup(payload, &when.field).is_some_and(|value| when.values.contains(value))
    {
        return None;
    }
    let mut report = request(pane, kind, event, &Map::new(), None);
    if let Some(path) = super::lookup(payload, &edit.path_field)
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty() && p.len() <= 2048 && !p.chars().any(char::is_control))
    {
        report["hook"]["edit_path"] = json!(path);
    }
    Some(report)
}

/// Why `send_hook_report` did not deliver a report.
#[derive(Debug)]
pub enum SendFailure {
    NotReported(NotReported),
    Call(crate::client::ClientError),
}

/// Builds the report for `event` (see `hook_report`) and sends it with `call`. A fitted report
/// refused because the kind's hook profile changed after the probe is fitted again with a fresh
/// probe, at most `PROFILE_ATTEMPTS` times in all and only while `more_time` holds.
pub fn send_hook_report(
    pane: &str,
    kind: &str,
    event: &str,
    payload: &Value,
    call: &mut dyn FnMut(Value) -> Result<Value, crate::client::ClientError>,
    more_time: &dyn Fn() -> bool,
) -> Result<Value, SendFailure> {
    use crate::client::ClientError;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let answer =
            call(json!({"pane": pane, "hook": {"kind": kind, "event": event, "needs": true}}))
                .map_err(SendFailure::Call)?;
        let needs: Needs = serde_json::from_value(answer)
            .map_err(|_| SendFailure::NotReported(NotReported::NeedsUnknown))?;
        let revision = needs.revision.clone();
        let mut safe_payload = payload.clone();
        if let Some(fields) = safe_payload.as_object_mut() {
            // A declared correlation field is replaced before it crosses the hook boundary.
            let digest_field = needs.digest.as_deref();
            if let Some(field) = digest_field {
                if let Some(Value::String(prompt)) = fields.get(field) {
                    if let Some(prompt) = digest_prompt(prompt, needs.digest_envelope.as_deref()) {
                        let digest = crate::work::sha256_hex(prompt.as_bytes());
                        fields.insert(field.to_owned(), Value::String(digest));
                    } else {
                        // Keep the lifecycle event but refuse the join. The raw prompt never
                        // crosses the hook boundary when its declared envelope is ambiguous.
                        fields.remove(field);
                    }
                } else {
                    fields.remove(field);
                }
            }
        }
        let mut report = match edit_request(pane, kind, event, payload, &needs) {
            Some(report) => report,
            None => hook_report(pane, kind, event, &safe_payload, || Some(needs))
                .map_err(SendFailure::NotReported)?,
        };
        if let Some(revision) = revision.filter(|r| r.len() <= 64) {
            report["hook"]["revision"] = Value::String(revision);
        }
        if !fits(&report) {
            return Err(SendFailure::NotReported(NotReported::Oversize));
        }
        match call(report) {
            Err(ClientError::Service(e))
                if e.code == PROFILE_CHANGED && attempt < PROFILE_ATTEMPTS && more_time() => {}
            Err(e) => return Err(SendFailure::Call(e)),
            Ok(v) => return Ok(v),
        }
    }
}

/// Extract exact task bytes from one declared provider wrapper. A bare single-line prompt is
/// preserved for the provider's unwrapped short-input form; multi-line wrappers must match once.
fn digest_prompt<'a>(prompt: &'a str, envelope: Option<&str>) -> Option<&'a str> {
    match envelope {
        None => Some(prompt),
        Some("pasted_content_v1") => {
            if !prompt.contains('\n') && !prompt.contains('\r') {
                return Some(prompt);
            }
            let rest = prompt.strip_prefix("\n\n<pasted_content id=\"")?;
            let (id, rest) = rest.split_once("\">\n")?;
            if id.len() != 4 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let closing = format!("\n</pasted_content id=\"{id}\">\n");
            let body = rest.strip_suffix(&closing)?;
            if body.contains("<pasted_content id=\"") || body.contains("</pasted_content id=\"") {
                return None;
            }
            Some(body)
        }
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests;
