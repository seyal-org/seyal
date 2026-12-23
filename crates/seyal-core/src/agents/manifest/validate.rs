//! Validation of the hook, older-installer and transcript data a manifest carries.

use super::*;

/// A name that is safe in a settings file and a shell word: letters, digits and `_`, plus `-`
/// when `dashes` (event names; payload field names take none).
fn plain(x: &str, dashes: bool) -> bool {
    !x.is_empty()
        && x.len() <= 64
        && x.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || (dashes && c == '-'))
}

/// Whether `v` may be one of a hooks `when`'s `values`: at most 256 bytes and no control
/// character. A payload value that is not can never select a rule; the hook process relies on
/// this when it must leave a compared field out of a report.
pub(crate) fn when_value_ok(v: &str) -> bool {
    v.len() <= MAX_STR && !v.chars().any(|c| c.is_control())
}

/// The first problem with a kind's older-installer data, if any.
pub(super) fn validate_legacy_hooks(k: &str, l: &LegacyHooks) -> Option<String> {
    let max = match l.mechanism {
        LegacyMechanism::Json => MAX_HOOK_EVENTS,
        LegacyMechanism::TomlNotify => 1,
    };
    if l.events.is_empty() || l.events.len() > max {
        return Some(format!(
            "{k}: legacy_hooks.events takes 1 to {max} entries for this mechanism"
        ));
    }
    if l.remove.len() > MAX_HOOK_EVENTS
        || (l.mechanism == LegacyMechanism::TomlNotify && !l.remove.is_empty())
    {
        return Some(format!(
            "{k}: legacy_hooks.remove is for json only, at most {MAX_HOOK_EVENTS} entries"
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for (e, st) in &l.events {
        if !plain(e, true)
            || !seen.insert(e.as_str())
            || !matches!(st.as_str(), "working" | "blocked" | "idle")
        {
            return Some(format!(
                "{k}: legacy_hooks events are unique plain names with a state of working, blocked or idle"
            ));
        }
    }
    if !l.remove.iter().all(|e| plain(e, true)) {
        return Some(format!("{k}: legacy_hooks.remove takes plain event names"));
    }
    None
}

/// The first problem with a kind's hook profile, if any.
pub(super) fn validate_hooks(k: &str, h: &HookProfile) -> Option<String> {
    let path_ok = |c: &str| {
        !c.is_empty()
            && c.len() <= 64
            && c != "."
            && c != ".."
            && !c
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
    };
    if h.settings.is_empty() || h.settings.len() > 4 || !h.settings.iter().all(|c| path_ok(c)) {
        return Some(format!(
            "{k}: hooks.settings is 1 to 4 plain names under the home directory (no '..' or separators)"
        ));
    }
    if h.events.is_empty() || h.events.len() > MAX_HOOK_EVENTS {
        return Some(format!(
            "{k}: hooks.events takes 1 to {MAX_HOOK_EVENTS} entries"
        ));
    }
    if h.rules.len() > MAX_HOOK_RULES {
        return Some(format!("{k}: hooks.rules takes at most {MAX_HOOK_RULES}"));
    }
    for (i, e) in h.events.iter().enumerate() {
        if !plain(&e.event, true) || h.events[..i].iter().any(|o| o.event == e.event) {
            return Some(format!(
                "{k}: hooks event {:?} must be a unique plain name",
                e.event
            ));
        }
        if !matches!(
            e.report.as_str(),
            "working"
                | "idle"
                | "blocked"
                | "done"
                | "failed"
                | "hook"
                | "subagent start"
                | "subagent stop"
        ) {
            return Some(format!(
                "{k}/{}: hooks report is a state, `hook`, `subagent start` or `subagent stop`",
                e.event
            ));
        }
    }
    let field = |f: &str| plain(f, false);
    if h.transcript_field.as_deref().is_some_and(|f| !field(f)) {
        return Some(format!(
            "{k}: hooks.transcript_field must be a plain payload field name"
        ));
    }
    if let Some(list) = &h.opt_in_events
        && (list.len() > MAX_HOOK_EVENTS || list.iter().any(|e| !plain(e, true)))
    {
        return Some(format!(
            "{k}: hooks.opt_in_events takes at most {MAX_HOOK_EVENTS} plain event names"
        ));
    }
    for r in &h.rules {
        if !h
            .events
            .iter()
            .any(|e| e.event == r.event && e.report == "hook")
        {
            return Some(format!(
                "{k}: hooks rule for {:?} needs an event with report `hook`",
                r.event
            ));
        }
        if let Some(w) = &r.when
            && (!field(&w.field)
                || w.values.is_empty()
                || w.values.len() > MAX_HOOK_VALUES
                || w.values.iter().any(|v| !when_value_ok(v)))
        {
            return Some(format!("{k}/{}: bad hooks `when`", r.event));
        }
        let fields_ok = match &r.out {
            HookOut::Blocked { detail, .. } => detail.as_deref().is_none_or(field),
            HookOut::Working => true,
            HookOut::Failed { fields } => {
                !fields.is_empty() && fields.len() <= 8 && fields.iter().all(|f| field(f))
            }
            HookOut::Idle { background, reply } => {
                background.as_deref().is_none_or(field) && reply.as_deref().is_none_or(field)
            }
        };
        if !fields_ok {
            return Some(format!(
                "{k}/{}: bad payload field name in hooks out",
                r.event
            ));
        }
    }
    None
}

/// The first problem with a kind's transcript profile, if any: bounded plain names, and roots
/// that are absolute (or under `~/`) with no `..`.
pub(super) fn validate_transcript(k: &str, t: &TranscriptProfile) -> Option<String> {
    let keys = |p: &[String]| !p.is_empty() && p.len() <= 4 && p.iter().all(|x| plain(x, false));
    let root_ok = |r: &str| {
        let rest = r.strip_prefix("~/").unwrap_or(r);
        (r.starts_with("~/") || r.starts_with('/'))
            && r.len() <= MAX_STR
            && !r.chars().any(|c| c.is_control())
            && rest.trim_matches('/').len() > 1
            && !rest.split('/').any(|c| c == "..")
    };
    if t.roots.is_empty() || t.roots.len() > 4 || !t.roots.iter().all(|r| root_ok(r)) {
        return Some(format!(
            "{k}: transcript.roots takes 1 to 4 absolute or `~/` directories with no '..'"
        ));
    }
    if !keys(&t.select.path)
        || t.select.equals.is_empty()
        || t.select.equals.len() > 64
        || t.select.equals.chars().any(|c| c.is_control())
    {
        return Some(format!("{k}: bad transcript.select"));
    }
    if !keys(&t.text.path)
        || t.text.item_types.is_empty()
        || t.text.item_types.len() > 4
        || !t.text.item_types.iter().all(|x| plain(x, true))
        || !plain(&t.text.field, false)
    {
        return Some(format!("{k}: bad transcript.text"));
    }
    None
}
