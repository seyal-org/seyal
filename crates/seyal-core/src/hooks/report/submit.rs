//! Prompt-submit events carry only lifecycle metadata and an optional turn-joining fingerprint.

use serde_json::{Map, Value};

use super::{
    HookProfile, Needs, background_fields, digest_prompt, event_fields, fields_read,
    profile_revision,
};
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

/// Select only scalar metadata on submissions. A declared matcher can use a boolean or string.
fn select(payload: &Value, names: &[String], digest: Option<&str>) -> Map<String, Value> {
    let mut fields = crate::hooks::bound_named(payload, names);
    fields.retain(|name, value| {
        Some(name.as_str()) != digest && (value.is_string() || value.is_boolean())
    });
    fields
}

/// 1.0.0 advertises matcher names, but only a matching local profile can confirm their values.
pub(super) fn verify_legacy_matches(
    profile: &HookProfile,
    event: &str,
    payload: &Value,
    needs: &mut Needs,
) {
    if needs.revision.as_deref() != Some(profile_revision(profile).as_str()) {
        return;
    }
    needs.legacy_matched = needs
        .matched
        .iter()
        .flatten()
        .filter(|field| {
            lookup(payload, field).is_some_and(|claim| {
                profile
                    .rules
                    .iter()
                    .filter(|rule| rule.event == event)
                    .filter_map(|rule| rule.when.as_ref())
                    .any(|matcher| matcher.field == **field && matcher.values.contains(claim))
            })
        })
        .cloned()
        .collect();
}

pub(super) fn outgoing(payload: &Value, needs: &Needs) -> Map<String, Value> {
    let digest = needs.digest.as_deref();
    let legacy;
    let names = if let Some(names) = &needs.submit_metadata {
        names
    } else {
        // In 1.0.0 `fields_read` put the transcript first, then the correlation's two
        // keys and prompt, then the rule fields. Deduplication can move a reused key earlier.
        let keys = digest
            .and_then(|field| needs.fields.iter().position(|name| name == field))
            .map_or(&[][..], |end| &needs.fields[end.saturating_sub(2)..end]);
        legacy = needs
            .exact
            .iter()
            .chain(keys)
            .chain(&needs.legacy_matched)
            .filter(|name| needs.fields.contains(name))
            .filter(|name| {
                needs.matched.as_ref().is_none_or(|matched| {
                    !matched.contains(name) || needs.legacy_matched.contains(name)
                })
            })
            .cloned()
            .collect();
        &legacy
    };
    let mut fields = select(payload, names, digest);
    if needs.submit_metadata.is_some() {
        for name in needs
            .matched
            .iter()
            .flatten()
            .filter(|name| !names.contains(name) && Some(name.as_str()) != digest)
        {
            if let Some(value) = lookup(payload, name).filter(|v| v.is_string() || v.is_boolean()) {
                if needs.submit_match_digests {
                    fields.insert(
                        name.clone(),
                        serde_json::json!({"digest": match_digest(value)}),
                    );
                } else {
                    fields.extend(select(payload, std::slice::from_ref(name), digest));
                }
            }
        }
    }
    if let Some(field) = digest
        && let Some(prompt) = lookup(payload, field).and_then(Value::as_str)
        && let Some(prompt) = digest_prompt(prompt, needs.digest_envelope.as_deref())
    {
        fields.insert(
            field.to_owned(),
            Value::String(crate::work::sha256_hex(prompt.as_bytes())),
        );
    }
    fields
}

fn match_digest(value: &Value) -> String {
    crate::work::sha256_hex(value.to_string().as_bytes())
}

/// Older hook helpers may send raw input. Keep the digest separate from fields used for mapping
/// and receipts. Only the exact digest of an armed task can complete a turn join.
pub(crate) fn intake_fields(
    profile: &HookProfile,
    event: &str,
    payload: &Value,
    transcript_anchor: Option<&str>,
) -> (Value, Option<String>, bool) {
    let Some(metadata) = metadata(profile, event) else {
        let mut names = fields_read(profile, event);
        names.extend(transcript_anchor.map(str::to_owned));
        let background = background_fields(profile, event);
        let fields = event_fields(payload, &names, |name| background.iter().any(|f| f == name));
        return (Value::Object(fields), None, false);
    };
    let digest = correlation(profile, event)
        .and_then(|c| lookup(payload, &c.prompt_field))
        .and_then(Value::as_str)
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .map(str::to_owned);
    let prompt = correlation(profile, event).map(|c| c.prompt_field.as_str());
    let mut fields = select(payload, &metadata, prompt);
    for matcher in profile
        .rules
        .iter()
        .filter(|rule| rule.event == event)
        .filter_map(|rule| rule.when.as_ref())
        .filter(|matcher| {
            !metadata.contains(&matcher.field) && Some(matcher.field.as_str()) != prompt
        })
    {
        let Some(claim) = lookup(payload, &matcher.field) else {
            continue;
        };
        if let Some(value) = matcher.values.iter().find(|value| {
            claim == *value
                || claim["digest"]
                    .as_str()
                    .is_some_and(|digest| digest == match_digest(value))
        }) {
            fields.insert(matcher.field.clone(), value.clone());
        }
    }
    (Value::Object(fields), digest, true)
}
