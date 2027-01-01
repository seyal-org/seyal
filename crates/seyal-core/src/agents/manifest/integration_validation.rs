//! Validation of hook, transcript and launch environment recipes.

use super::*;

/// The longest `[integration.plugin]` text.
const MAX_PLUGIN: usize = 12 * 1024;

/// The most `launch.pane_env` entries a profile may hold.
const MAX_PANE_ENV: usize = 8;

/// The first problem with a kind's `launch.pane_env`, if any: `NAME=value` entries with a plain
/// name that is off the safety floor (`SEYAL_`, loader, shell and runtime start-up variables, `PATH`).
pub(super) fn validate_pane_env(k: &str, entries: &[String]) -> Option<String> {
    if entries.len() > MAX_PANE_ENV {
        return Some(format!(
            "{k}: launch.pane_env takes at most {MAX_PANE_ENV} entries"
        ));
    }
    entries.iter().find_map(|entry| {
        (entry.len() > MAX_STR
            || entry.chars().any(char::is_control)
            || crate::childenv::parse_env_entry(entry, &[]).is_none()).then(|| {
            format!(
                "{k}: launch.pane_env entry {entry:?} must be NAME=value with a plain name that is not refused (SEYAL_*, loader, shell and runtime start-up variables, PATH)"
            )
        })
    })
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
    let places = |parts: &[String]| {
        !parts.is_empty() && parts.len() <= 4 && parts.iter().all(|c| path_ok(c))
    };
    if let Some(guard) = &h.shared_server {
        let literal = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        };
        if !literal(&guard.executable)
            || guard.argv.is_empty()
            || guard.argv.len() > 8
            || !guard.argv.iter().all(|s| literal(s))
            || h.plugin.is_some()
            || h.events.iter().any(|event| event.report != "hook")
        {
            return Some(format!(
                "{k}: a shared-server guard needs a process basename, literal argv markers and JSON hooks"
            ));
        }
    }
    match (&h.plugin, h.settings.is_empty()) {
        (None, _) if !places(&h.settings) => {
            return Some(format!(
                "{k}: hooks.settings is 1 to 4 plain names under the home directory (no '..' or separators)"
            ));
        }
        (Some(_), false) => {
            return Some(format!(
                "{k}: a plugin and hooks.settings are alternatives; declare one"
            ));
        }
        (Some(p), true) if !places(&p.path) || p.text.is_empty() || p.text.len() > MAX_PLUGIN => {
            return Some(format!(
                "{k}: plugin.path is 1 to 4 plain names under the home directory, and plugin.text is 1 to {MAX_PLUGIN} bytes"
            ));
        }
        _ => {}
    }
    if h.events.is_empty() || h.events.len() > MAX_HOOK_EVENTS {
        return Some(format!(
            "{k}: hooks.events takes 1 to {MAX_HOOK_EVENTS} entries"
        ));
    }
    if !h.matcher_events.is_empty()
        && (h.shape != HookShape::Named
            || h.matcher_events.len() > MAX_HOOK_EVENTS
            || h.matcher_events.iter().enumerate().any(|(i, name)| {
                h.matcher_events[..i].contains(name) || !h.events.iter().any(|e| e.event == *name)
            }))
    {
        return Some(format!(
            "{k}: matcher_events must name distinct events in a named hook profile"
        ));
    }
    if h.prompt_submit_events.len() > MAX_HOOK_EVENTS
        || h.prompt_submit_events.iter().enumerate().any(|(i, name)| {
            h.prompt_submit_events[..i].contains(name) || !h.events.iter().any(|e| e.event == *name)
        })
    {
        return Some(format!(
            "{k}: hooks.prompt_submit_events must name distinct declared events"
        ));
    }
    if h.rules.len() > MAX_HOOK_RULES {
        return Some(format!("{k}: hooks.rules takes at most {MAX_HOOK_RULES}"));
    }
    for (i, e) in h.events.iter().enumerate() {
        if !event_name(&e.event) || h.events[..i].iter().any(|o| o.event == e.event) {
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
    let plain_field = |f: &str| plain(f, false);
    let field = |f: &str| field_path(f);
    if let Some(edit) = &h.edit
        && (!field(&edit.path_field)
            || !h
                .events
                .iter()
                .any(|e| e.event == edit.event && e.report == "hook")
            || h.correlation
                .as_ref()
                .is_some_and(|c| edit.event == c.submit_event || edit.event == c.stop_event)
            || h.rules.iter().any(|r| {
                r.event == edit.event && (r.when.is_some() || !matches!(r.out, HookOut::Working))
            })
            || edit.when.as_ref().is_some_and(|w| {
                !field(&w.field)
                    || w.values.is_empty()
                    || w.values.len() > MAX_HOOK_VALUES
                    || w.values
                        .iter()
                        .any(|v| v.as_str().is_none_or(|s| !when_value_ok(s)))
            }))
    {
        return Some(format!(
            "{k}: hooks.edit needs a declared edit hook, a path field and an optional tool filter"
        ));
    }
    if h.transcript_field
        .as_deref()
        .is_some_and(|f| !plain_field(f))
    {
        return Some(format!(
            "{k}: hooks.transcript_field must be a plain payload field name"
        ));
    }
    if h.session_field.as_deref().is_some_and(|f| !plain_field(f)) {
        return Some(format!(
            "{k}: hooks.session_field must be a plain payload field name"
        ));
    }
    if h.legacy_omit_field
        .as_deref()
        .is_some_and(|f| !plain_field(f))
    {
        return Some(format!(
            "{k}: hooks.legacy_omit_field must be a plain payload field name"
        ));
    }
    if let Some(c) = &h.correlation {
        let declared = |event: &str| {
            h.events
                .iter()
                .any(|e| e.event == event && e.report == "hook")
        };
        let unique_fields: std::collections::HashSet<&str> = [
            c.session_field.as_str(),
            c.submit_key_field.as_str(),
            c.prompt_field.as_str(),
            c.reply_field.as_str(),
        ]
        .into_iter()
        .collect();
        if !event_name(&c.submit_event)
            || !event_name(&c.stop_event)
            || c.submit_event == c.stop_event
            || !declared(&c.submit_event)
            || !declared(&c.stop_event)
            || [&c.session_field, &c.submit_key_field, &c.prompt_field, &c.reply_field]
                .iter()
                .any(|f| !plain_field(f))
            || unique_fields.len() != 4
            || c.prompt_envelope
                .as_deref()
                .is_some_and(|envelope| envelope != "pasted_content_v1")
            || !h.rules.iter().any(|r| r.event == c.submit_event && matches!(r.out, HookOut::Working))
            || !h.rules.iter().any(|r| r.event == c.stop_event
                && matches!(&r.out, HookOut::Idle { reply: Some(field), .. } if field == &c.reply_field))
        {
            return Some(format!("{k}: hooks.correlation needs distinct declared hook events and plain field names"));
        }
    }
    if let Some(list) = &h.opt_in_events
        && (list.len() > MAX_HOOK_EVENTS || list.iter().any(|e| !event_name(e)))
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
                || w.values
                    .iter()
                    .any(|v| !v.is_boolean() && !v.as_str().is_some_and(when_value_ok)))
        {
            return Some(format!("{k}/{}: bad hooks `when`", r.event));
        }
        let fields_ok = match &r.out {
            HookOut::Blocked { wait, detail } => {
                *wait != HookWait::Background && detail.as_deref().is_none_or(field)
            }
            HookOut::Working | HookOut::Background => true,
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

pub(super) fn supports_transcript_outcome(
    hooks: Option<&HookProfile>,
    outcome: &TranscriptOutcomeProfile,
) -> bool {
    hooks.is_some_and(|hooks| {
        hooks.session_field.is_some()
            && hooks.transcript_field.is_some()
            && hooks
                .events
                .iter()
                .any(|event| event.event == outcome.event && event.report == "hook")
            && !hooks.rules.iter().any(|rule| rule.event == outcome.event)
            && hooks
                .correlation
                .as_ref()
                .is_none_or(|c| c.stop_event != outcome.event)
    })
}

/// The first problem with a kind's transcript profile, if any: bounded plain names, and roots
/// that are absolute (or under `~/`) with no `..`.
pub(super) fn validate_transcript(
    k: &str,
    launch: &[String],
    hooks: Option<&HookProfile>,
    t: &TranscriptProfile,
) -> Option<String> {
    let keys = |p: &[String]| !p.is_empty() && p.len() <= 4 && p.iter().all(|x| plain(x, false));
    let root_ok = |r: &str| {
        let rest = r.strip_prefix("~/").unwrap_or(r);
        (r.starts_with("~/") || r.starts_with('/'))
            && r.len() <= MAX_STR
            && !r.chars().any(|c| c.is_control())
            && rest.trim_matches('/').len() > 1
            && !rest.split('/').any(|c| c == "..")
    };
    if let Some(parts) = &t.session_file
        && (!t.command.is_empty()
            || t.session_path.is_some()
            || t.reply.is_some()
            || parts.len() < 2
            || parts.len() > 8
            || parts[..parts.len() - 1]
                .iter()
                .filter(|s| s.as_str() == "{session}")
                .count()
                != 1
            || !parts.last().is_some_and(|s| s.ends_with(".jsonl"))
            || !parts.iter().all(|s| {
                s == "{session}"
                    || (s != "."
                        && s != ".."
                        && !s.is_empty()
                        && s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)))
            }))
    {
        return Some(format!(
            "{k}: session_file needs one {{session}} directory and a JSONL filename"
        ));
    }
    if t.command.is_empty() {
        if t.messages_path.is_some()
            || t.roots.is_empty()
            || t.roots.len() > 4
            || !t.roots.iter().all(|r| root_ok(r))
        {
            return Some(format!(
                "{k}: a file transcript takes 1 to 4 absolute or `~/` roots with no '..'"
            ));
        }
    } else if !t.roots.is_empty()
        || t.reply.is_some()
        || t.command.first() != launch.first()
        || t.command.len() < 3
        || t.command.last().map(String::as_str) != Some("{session}")
        || t.command[..t.command.len() - 1]
            .iter()
            .any(|arg| !when_value_ok(arg) || arg.contains(['{', '}']))
        || crate::agents::launch::check_argv(&t.command).is_err()
    {
        return Some(format!(
            "{k}: transcript.command must use the kind's launch executable and end with one {{session}} argument; roots and reply are file-only"
        ));
    }
    if t.messages_path
        .as_ref()
        .is_some_and(|path| !path.is_empty() && !keys(path))
    {
        return Some(format!("{k}: bad transcript.messages_path"));
    }
    if let Some(o) = &t.outcome
        && (!t.command.is_empty()
            || t.session_path.is_none()
            || !supports_transcript_outcome(hooks, o)
            || !plain(&o.anchor_field, false)
            || [
                &o.record.path,
                &o.started.path,
                &o.anchor_id,
                &o.anchor_parent,
                &o.answer_id,
                &o.turn_id,
                &o.reason,
                &o.completed_when.path,
            ]
            .iter()
            .any(|path| !keys(path))
            || o.hook_event.as_ref().is_some_and(|path| !keys(path))
            || o.failed.is_empty()
            || o.failed.len() > 8
            || o.failed.contains(&o.completed)
            || [
                &o.record.equals,
                &o.started.equals,
                &o.completed,
                &o.completed_when.equals,
            ]
            .into_iter()
            .chain(&o.failed)
            .any(|s| s.is_empty() || !when_value_ok(s)))
    {
        return Some(format!("{k}: invalid file transcript outcome profile"));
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
    if t.session_path.as_ref().is_some_and(|path| !keys(path)) {
        return Some(format!("{k}: bad transcript.session_path"));
    }
    if t.reply
        .as_ref()
        .is_some_and(|reply| !keys(&reply.session_path) || !keys(&reply.turn_path))
    {
        return Some(format!("{k}: bad transcript.reply identity paths"));
    }
    None
}
