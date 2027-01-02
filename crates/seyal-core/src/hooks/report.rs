//! The `pane.report` a hook process sends for an event the daemon maps. One control frame carries
//! it: the request is measured the way the sender's own check measures it (envelope included).
//! When the payload must be cut, only what cannot change the mapped outcome is cut: a value a
//! `when` compares is never shortened, no unfinished task is dropped, and the transcript path goes
//! whole or not at all. An event that cannot be sent so is not reported.

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::HookProfile;

mod submit;
pub(crate) use submit::intake_fields;

/// Smallest text a field is cut to while the request is still too large; below it the field goes.
const FLOOR: usize = 64;

/// Most field names taken from the daemon's answer. A valid profile names at most 577 for one
/// event (64 rules, each with a `when` field and up to 8 `failed` fields, and the transcript field).
const MAX_NEEDED: usize = 1024;

/// The released helper omits the named field for unrecognized digest envelopes.
const OMIT_ENVELOPE: &str = "omit";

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
    // Only a declared event may carry structured path and tool receipts.
    if profile
        .events
        .iter()
        .any(|declared| declared.event == event)
    {
        names.extend(RECEIPT_FIELDS.iter().copied().map(str::to_owned));
    }
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names
}

fn exact_fields<'a>(profile: &'a HookProfile, event: &str) -> Vec<&'a str> {
    let mut keys: Vec<_> = profile
        .transcript_field
        .iter()
        .chain(&profile.session_field)
        .map(String::as_str)
        .collect();
    if let Some(c) = &profile.correlation
        && (event == c.submit_event || event == c.stop_event)
    {
        for key in [&c.session_field, &c.submit_key_field] {
            if !keys.contains(&key.as_str()) {
                keys.push(key);
            }
        }
    }
    keys
}

fn background_fields(profile: &HookProfile, event: &str) -> Vec<String> {
    profile
        .rules
        .iter()
        .filter(|rule| rule.event == event)
        .filter_map(|rule| {
            if let super::HookOut::Idle { background, .. } = &rule.out {
                background.clone()
            } else {
                None
            }
        })
        .collect()
}

fn event_fields(
    payload: &Value,
    names: &[String],
    background: impl Fn(&str) -> bool,
) -> Map<String, Value> {
    let mut fields = super::bound_named(payload, names);
    fields.retain(|name, value| !value.is_array() || background(name));
    fields
}

/// The daemon's answer to a hook's `needs` question for `event`: every field the event's rules
/// read (`needs`), those a `when` compares (`match`), and the transcript path field (`exact`).
pub fn needs_answer(profile: &HookProfile, event: &str) -> Value {
    needs_answer_with_anchor(profile, event, None)
}

pub(crate) fn needs_answer_with_anchor(
    profile: &HookProfile,
    event: &str,
    transcript_anchor: Option<&str>,
) -> Value {
    let mut fields = fields_read(profile, event);
    let mut exact = exact_fields(profile, event);
    if let Some(anchor) = transcript_anchor {
        if !fields.iter().any(|field| field == anchor) {
            fields.push(anchor.to_owned());
        }
        if !exact.contains(&anchor) {
            exact.push(anchor);
        }
    }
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
        "needs": fields,
        "match": matched,
        "background": background_fields(profile, event),
        "exact": exact,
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
    if answer["digest"].is_null()
        && let Some(field) = profile.legacy_omit_field.as_deref()
        && !fields.iter().any(|needed| {
            needed == field
                || needed
                    .strip_prefix(field)
                    .is_some_and(|suffix| suffix.starts_with('.'))
        })
    {
        answer["digest"] = json!(field);
        answer["digest_envelope"] = json!(OMIT_ENVELOPE);
    }
    if let Some(metadata) = submit::metadata(profile, event) {
        answer["submit_metadata"] = json!(metadata);
        answer["submit_match_digests"] = json!(true);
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
    /// Names that may carry a list of unfinished background jobs.
    #[serde(default)]
    pub background: Option<Vec<String>>,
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
    /// The session, turn and path fields allowed on a prompt submission.
    #[serde(default)]
    pub submit_metadata: Option<Vec<String>>,
    /// The service can resolve a matcher fingerprint against values in the active profile.
    #[serde(default)]
    pub submit_match_digests: bool,
    /// Legacy match fields whose payload values equal a rule in the exact local profile.
    #[serde(skip)]
    legacy_matched: Vec<String>,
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
        Value::Bool(_) | Value::Object(_) if compared => Cut::Keep,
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

/// Project only fields declared for the event, then fit them into one control frame.
pub fn hook_report(
    pane: &str,
    kind: &str,
    event: &str,
    payload: &Value,
    needed: impl FnOnce() -> Option<Needs>,
) -> Result<Value, NotReported> {
    if !fits(&request(pane, kind, event, &Map::new(), None)) {
        return Err(NotReported::NameTooLong);
    }
    let mut needs = needed().ok_or(NotReported::NeedsUnknown)?;
    needs.fields.truncate(MAX_NEEDED);
    if needs.digest_envelope.as_deref() == Some(OMIT_ENVELOPE) {
        // Current helpers already send only the listed fields. This is not turn correlation.
        needs.digest = None;
    }
    let mut kept = if submit::is_prompt_submit(event)
        || needs.submit_metadata.is_some()
        || needs.digest.is_some()
    {
        submit::outgoing(payload, &needs)
    } else {
        let mut fields = event_fields(payload, &needs.fields, |name| {
            needs.background.as_ref().map_or_else(
                || {
                    !RECEIPT_FIELDS.contains(&name)
                        && !needs.exact.iter().any(|field| field == name)
                        && !needs.matched.iter().flatten().any(|field| field == name)
                },
                |names| names.iter().any(|field| field == name),
            )
        });
        if needs.background.is_none() {
            // Release 1.0.0 cannot identify list fields in its answer. Keep the count
            // of unfinished jobs without sending text nested under a possible scalar.
            for tasks in fields.values_mut().filter_map(Value::as_array_mut) {
                for task in tasks {
                    *task = Value::Object(Map::new());
                }
            }
        }
        fields
    };
    let revision = needs.revision.as_deref().filter(|r| r.len() <= 64);
    if !fit(&mut kept, &needs, |fields| {
        fits(&request(pane, kind, event, fields, revision))
    }) {
        return Err(NotReported::Oversize);
    }
    Ok(request(pane, kind, event, &kept, revision))
}

/// The one path a declared edit event may report: never file content or typed text.
fn edit_path<'a>(payload: &'a Value, needs: &Needs, event: &str) -> Option<&'a str> {
    let edit = needs.edit.as_ref().filter(|edit| edit.event == event)?;
    if let Some(when) = &edit.when
        && !super::lookup(payload, &when.field).is_some_and(|value| when.values.contains(value))
    {
        return None;
    }
    super::lookup(payload, &edit.path_field)
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty() && p.len() <= 2048 && !p.chars().any(char::is_control))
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
        let mut needs: Needs = serde_json::from_value(answer)
            .map_err(|_| SendFailure::NotReported(NotReported::NeedsUnknown))?;
        if needs.background.is_none()
            && needs.submit_metadata.is_none()
            && (submit::is_prompt_submit(event) || needs.digest.is_some())
            && needs
                .matched
                .as_ref()
                .is_some_and(|names| !names.is_empty())
            && needs.revision.is_some()
        {
            let profiles = crate::runtime::Runtime::default_read_only_agent_profiles();
            if let Some(profile) = profiles
                .active
                .kind(kind)
                .and_then(|kind| kind.hooks.as_ref())
            {
                submit::verify_legacy_matches(profile, event, payload, &mut needs);
            }
        }
        // The allow-list decides what leaves the helper for every event. An edit event adds
        // only its one declared path, and only when the service's answer declares it (a 1.0.0
        // service does not, so no path is sent then).
        let edit_path = edit_path(payload, &needs, event);
        let mut report = hook_report(pane, kind, event, payload, || Some(needs))
            .map_err(SendFailure::NotReported)?;
        if let Some(path) = edit_path {
            report["hook"]["edit_path"] = json!(path);
            // The state this event reports matters more than the path: never lose both.
            if !fits(&report)
                && let Some(hook) = report["hook"].as_object_mut()
            {
                hook.remove("edit_path");
            }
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
