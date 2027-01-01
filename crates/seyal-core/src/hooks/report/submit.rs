//! Prompt-submit events carry only lifecycle metadata and an optional turn-joining fingerprint.

use serde_json::{Map, Value};

use super::{HookProfile, Needs, digest_prompt};
use crate::hooks::lookup;

pub(super) fn is_prompt_submit(event: &str) -> bool {
    let name: String = event
        .bytes()
        .filter(u8::is_ascii_alphabetic)
        .map(|b| b.to_ascii_lowercase() as char)
        .collect();
    matches!(
        name.as_str(),
        "userpromptsubmit"
            | "userpromptsubmitted"
            | "promptsubmit"
            | "promptsubmitted"
            | "beforesubmitprompt"
            | "beforepromptsubmit"
    )
}

fn correlation<'a>(
    profile: &'a HookProfile,
    event: &str,
) -> Option<&'a crate::agents::manifest::HookCorrelation> {
    profile
        .correlation
        .as_ref()
        .filter(|c| c.submit_event == event)
}

pub(super) fn metadata(profile: &HookProfile, event: &str) -> Option<Vec<String>> {
    let correlation = correlation(profile, event);
    if !is_prompt_submit(event)
        && correlation.is_none()
        && !profile
            .prompt_submit_events
            .iter()
            .any(|declared| declared == event)
    {
        return None;
    }
    let names = std::iter::once("cwd")
        .chain(profile.session_field.as_deref())
        .chain(profile.transcript_field.as_deref())
        .chain(
            correlation
                .into_iter()
                .flat_map(|c| [c.session_field.as_str(), c.submit_key_field.as_str()]),
        )
        .filter(|field| correlation.is_none_or(|c| field != &c.prompt_field));
    Some(names.map(str::to_owned).collect())
}

/// Copy only the selected scalar fields, even when the provider puts them in a nested object.
/// Profile rules may otherwise name arbitrary paths into the same object as the prompt.
fn select(payload: &Value, names: impl Iterator<Item = impl AsRef<str>>) -> Map<String, Value> {
    names
        .filter_map(|name| {
            let name = name.as_ref();
            let value = lookup(payload, name)?.as_str()?;
            Some((name.to_owned(), Value::String(value.to_owned())))
        })
        .collect()
}

pub(super) fn outgoing(payload: &Value, needs: &Needs) -> Value {
    let digest = needs.digest.as_deref();
    let mut fields = if let Some(names) = &needs.submit_metadata {
        select(
            payload,
            names.iter().filter(|name| Some(name.as_str()) != digest),
        )
    } else {
        // Older daemons report the path and session names as exact and do not advertise
        // submit metadata. Retain the standard keys and the other fields used by correlation.
        let names = [
            "cwd",
            "session_id",
            "sessionId",
            "transcript_path",
            "transcriptPath",
            "prompt_id",
            "turn_id",
            "turnId",
        ];
        select(
            payload,
            names
                .into_iter()
                .chain(needs.exact.iter().map(String::as_str))
                .filter(|name| Some(*name) != digest),
        )
    };
    if let Some(field) = digest
        && let Some(prompt) = lookup(payload, field).and_then(Value::as_str)
        && let Some(prompt) = digest_prompt(prompt, needs.digest_envelope.as_deref())
    {
        fields.insert(
            field.to_owned(),
            Value::String(crate::work::sha256_hex(prompt.as_bytes())),
        );
    }
    Value::Object(fields)
}

/// Older hook helpers may send raw input. Keep the digest separate from fields used for mapping
/// and receipts. Only the exact digest of an armed task can complete a turn join.
pub(crate) fn intake_submit(
    profile: &HookProfile,
    event: &str,
    payload: &Value,
) -> Option<(Value, Option<String>)> {
    let metadata = metadata(profile, event)?;
    let digest = correlation(profile, event)
        .and_then(|c| lookup(payload, &c.prompt_field))
        .and_then(Value::as_str)
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .map(str::to_owned);
    Some((Value::Object(select(payload, metadata.iter())), digest))
}
