//! What a person is told before deciding on an approval, computed by Core alone.
//!
//! The risk, the plain-language effect and the target come from the action registry
//! (`policy_table.rs`: scope, effect, sensitivity, idempotency) and from the request's real
//! parameters. Nothing the requesting agent wrote can change them: its own title and detail travel
//! beside this as a separate, labelled claim. An action with no registry row is `unrated`; a client
//! must not offer a one-click allow for it.

use serde_json::{Value, json};

use crate::{
    access,
    policy::{self, Effect, Idempotency, Sensitivity},
    redact::scrub,
    runtime::{ACTIONS, Runtime},
};

/// Version of the `review` object, so a client can tell what it may rely on.
pub(crate) const REVIEW_VERSION: u32 = 1;
/// Most characters of exact parameters a review carries. Anything longer is refused where a
/// schedule or subscription is created, and flagged `params_truncated` if it ever reaches here.
pub(crate) const MAX_PARAMS_CHARS: usize = 2_000;

/// Text somebody else chose (a pane title, a schedule name), made safe to show as a claim:
/// control, zero-width and bidirectional formatting characters are dropped, the length is bounded.
pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .take(120)
        .collect()
}

/// Zero-width and bidirectional formatting characters: invisible, and able to disguise text.
pub(crate) fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}')
}

/// Risk from the registry row alone. Lower is quieter.
fn level(effect: Effect, sensitivity: Sensitivity) -> &'static str {
    let by_effect = match effect {
        Effect::Observe => 0,
        Effect::Mutate => 1,
        Effect::Input | Effect::Execute | Effect::Destroy | Effect::Authority => 2,
    };
    let by_data = match sensitivity {
        Sensitivity::Normal => 0,
        Sensitivity::Content => 1,
        Sensitivity::Secret => 2,
    };
    match by_effect.max(by_data) {
        0 => "low",
        1 => "medium",
        _ => "high",
    }
}

/// One plain sentence per effect: what happens when the action runs.
fn consequence(effect: Effect) -> &'static str {
    match effect {
        Effect::Observe => "Only reads. Nothing changes.",
        Effect::Mutate => {
            "Changes stored data. That can be Seyal's own state or files, commits, the clipboard or a web page."
        }
        Effect::Input => {
            "Types into a program in a terminal as if you had typed it. The program decides what that does."
        }
        Effect::Execute => "Starts a program, command, agent or script on this computer.",
        Effect::Destroy => {
            "Closes or deletes something. Seyal cannot promise it can be brought back."
        }
        Effect::Authority => {
            "Changes who or what is allowed to act: access tokens, secrets, plugins, hooks or trust."
        }
    }
}

fn flags(effect: Effect, sensitivity: Sensitivity, idempotency: Idempotency) -> Vec<&'static str> {
    let mut f = Vec::new();
    match effect {
        Effect::Observe => {}
        Effect::Mutate => f.push("changes_state"),
        Effect::Input => {
            f.push("sends_input");
            f.push("runs_program");
        }
        Effect::Execute => f.push("runs_program"),
        Effect::Destroy => f.push("destructive"),
        Effect::Authority => f.push("changes_access"),
    }
    match sensitivity {
        Sensitivity::Normal => {}
        Sensitivity::Content => f.push("reads_content"),
        Sensitivity::Secret => f.push("reads_secrets"),
    }
    if idempotency == Idempotency::Once && effect != Effect::Observe {
        f.push("repeats_each_call");
    }
    f
}

impl Runtime {
    /// A pane title is chosen by whatever runs in the pane: shown only as a claimed label.
    fn pane_label(&self, id: &str) -> Option<String> {
        let m = self.model.locked();
        let p = m.panes.iter().find(|p| p.id == id)?;
        let t = p.title_override.as_deref().unwrap_or(&p.title);
        Some(if t.trim().is_empty() {
            id.to_string()
        } else {
            plain(t)
        })
    }

    /// The real targets named by `params`: only parameters the registry declares as targets.
    /// Their labels are claims (see [`plain`]) and go in `claimed`, never here.
    fn review_targets(&self, action: &str, params: &Value) -> (Vec<Value>, Vec<Value>) {
        let mut targets = Vec::new();
        let mut labels = Vec::new();
        for (param, kind) in access::target_params(action) {
            let Some(id) = params.get(param).and_then(Value::as_str) else {
                continue;
            };
            targets.push(json!({"kind": kind, "id": id}));
            if let Some(label) = (kind == "pane").then(|| self.pane_label(id)).flatten() {
                labels.push(json!({"id": id, "label": label}));
            }
        }
        (targets, labels)
    }

    /// Who is asking, as far as Core can verify: the pane whose token made the call, else the
    /// connection. The name an agent gives itself is not part of this.
    fn review_asker(&self) -> (Value, Option<String>) {
        let caller = access::current();
        if let Some((pane, _)) = access::spawn_source(&caller) {
            return (json!({"kind": "pane", "pane": pane}), self.pane_label(pane));
        }
        match crate::runtime::state::current_ctx()
            .and_then(|c| c["client"].as_str().map(String::from))
        {
            Some(client) => (json!({"kind": "client", "client": client}), None),
            None => (json!({"kind": "unknown"}), None),
        }
    }

    /// The Core-computed `review` object for deciding on `action` with `params`. `approve_via` is
    /// the typed action that records this decision when answering the request alone is not enough
    /// (a schedule's approval is bound to a digest by `schedule.approve`).
    pub(crate) fn approval_review(
        &self,
        action: &str,
        params: &Value,
        approve_via: Option<Value>,
    ) -> Value {
        let full = scrub(&params.to_string(), &self.redactions());
        let truncated = full.chars().count() > MAX_PARAMS_CHARS;
        let exact = full.chars().take(MAX_PARAMS_CHARS).collect::<String>();
        let (asked_by, asker_label) = self.review_asker();
        let (targets, target_labels) = self.review_targets(action, params);
        let mut out = json!({
            "version": REVIEW_VERSION,
            "action": action,
            "asked_by": asked_by,
            "targets": targets,
            "params": exact,
            "params_truncated": truncated,
            "approve_via": approve_via,
            // Names that whatever runs in a pane, or the requester, chose: claims, not facts.
            "claimed": {"asker_label": asker_label, "target_labels": target_labels, "name": null},
        });
        let spec = ACTIONS.iter().find(|s| s.name == action);
        let row = spec.and_then(policy::of);
        let (Some(spec), Some(p)) = (spec, row) else {
            out["risk"] = json!("unrated");
            out["summary"] = Value::Null;
            out["consequence"] = json!("Seyal has no safety rating for this action.");
            out["flags"] = json!([]);
            return out;
        };
        out["scope"] = json!(p.scope);
        out["effect"] = json!(p.effect.name());
        out["risk"] = json!(level(p.effect, p.sensitivity));
        out["summary"] = json!(crate::presentation::approval_summary(
            action,
            spec.description
        ));
        // The registry's own, technical description: shown only under the exact details.
        out["description"] = json!(spec.description);
        out["consequence"] = json!(consequence(p.effect));
        out["flags"] = json!(flags(p.effect, p.sensitivity, p.idempotency));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_without_a_registry_row_is_unrated() {
        let rt = Runtime::with_state(None);
        let r = rt.approval_review("no.such.action", &json!({"x": 1}), None);
        assert_eq!(r["risk"], "unrated", "{r}");
        assert!(r["summary"].is_null() && r["effect"].is_null());
        assert_eq!(r["flags"], json!([]));
    }

    #[test]
    fn claimed_labels_lose_direction_and_control_characters() {
        let t = plain("ok\u{202E}evil\u{200B}\u{0007}name");
        assert_eq!(t, "okevilname");
        assert_eq!(plain(&"x".repeat(500)).chars().count(), 120);
    }

    #[test]
    fn mutate_never_claims_to_touch_only_seyal() {
        let c = consequence(Effect::Mutate);
        assert!(c.contains("files") && c.contains("clipboard"), "{c}");
    }

    #[test]
    fn long_params_are_flagged_not_silently_cut() {
        let rt = Runtime::with_state(None);
        let long = json!({"c": "echo hi".to_string() + &" ".repeat(3000) + "; shred ~/x"});
        let r = rt.approval_review("session.close", &long, None);
        assert_eq!(r["params_truncated"], true);
        let short = rt.approval_review("session.close", &json!({}), None);
        assert_eq!(short["params_truncated"], false);
    }

    #[test]
    fn risk_comes_from_effect_and_data_never_lower() {
        assert_eq!(level(Effect::Observe, Sensitivity::Normal), "low");
        assert_eq!(level(Effect::Observe, Sensitivity::Content), "medium");
        assert_eq!(level(Effect::Observe, Sensitivity::Secret), "high");
        assert_eq!(level(Effect::Mutate, Sensitivity::Normal), "medium");
        for e in [
            Effect::Input,
            Effect::Execute,
            Effect::Destroy,
            Effect::Authority,
        ] {
            assert_eq!(level(e, Sensitivity::Normal), "high");
        }
    }

    #[test]
    fn flags_name_what_the_registry_row_says() {
        let f = flags(Effect::Destroy, Sensitivity::Content, Idempotency::Once);
        assert_eq!(f, ["destructive", "reads_content", "repeats_each_call"]);
        assert!(flags(Effect::Observe, Sensitivity::Normal, Idempotency::Safe).is_empty());
    }
}
