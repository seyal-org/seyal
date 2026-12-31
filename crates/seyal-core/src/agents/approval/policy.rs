//! The rules of the decision: who may answer a prompt and how. Pure data and functions (no
//! runtime state), so they are tested directly.

use std::time::Instant;

use serde::Deserialize;

use crate::agents::manifest::Rule as ScreenRule;

pub(super) const MAX_RULES: usize = 64;
pub(super) const MAX_WORD: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Approve,
    Deny,
}

impl Choice {
    pub(super) fn name(self) -> &'static str {
        match self {
            Choice::Approve => "approve",
            Choice::Deny => "deny",
        }
    }
    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "approve" => Some(Choice::Approve),
            "deny" => Some(Choice::Deny),
            _ => None,
        }
    }
    pub(super) fn keys(self, rule: &ScreenRule) -> &[String] {
        match self {
            Choice::Approve => &rule.approve_keys,
            Choice::Deny => &rule.deny_keys,
        }
    }
}

/// One entry of the `agents.approval_rules` setting.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolicyRule {
    #[serde(default)]
    pub id: String,
    /// The agent kind, exactly as started (`None`: any kind).
    pub kind: Option<String>,
    /// The id of the manifest screen rule that recognised the prompt.
    pub rule: Option<String>,
    /// That rule's `digest` (`agent.blocked` shows it). Required to approve: a rule of the same id
    /// that was redefined no longer matches.
    pub digest: Option<String>,
    /// Only for children below the agent of this name.
    pub root: Option<String>,
    pub decision: String,
}

/// Why `agents.approval_rules` is unusable, in words for the person who wrote it.
#[derive(Debug)]
pub(crate) struct RuleError(std::string::String);

impl RuleError {
    fn new(why: impl Into<std::string::String>) -> Self {
        RuleError(why.into())
    }
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Parses the setting. An approving rule must name the prompt class (`rule`) and its digest; a
/// blanket yes is refused. Anything invalid makes the whole list unusable (so a person decides),
/// never partial.
pub(crate) fn parse_rules(text: &str) -> Result<Vec<PolicyRule>, RuleError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(vec![]);
    }
    let mut rules: Vec<PolicyRule> = serde_json::from_str(text)
        .map_err(|e| RuleError::new(format!("agents.approval_rules: {e}")))?;
    if rules.len() > MAX_RULES {
        return Err(RuleError::new(format!(
            "agents.approval_rules: at most {MAX_RULES} rules"
        )));
    }
    for (i, r) in rules.iter_mut().enumerate() {
        if r.id.is_empty() {
            r.id = format!("rule{}", i + 1);
        }
        let Some(choice) = Choice::parse(&r.decision) else {
            return Err(RuleError::new(format!(
                "{}: decision is approve or deny",
                r.id
            )));
        };
        if choice == Choice::Approve && (r.rule.is_none() || r.digest.is_none()) {
            return Err(RuleError::new(format!(
                "{}: an approving rule must name the prompt rule and its digest (agent.blocked shows both)",
                r.id
            )));
        }
        for w in [&r.id]
            .into_iter()
            .chain(r.kind.iter())
            .chain(r.rule.iter())
            .chain(r.digest.iter())
            .chain(r.root.iter())
        {
            if w.is_empty() || w.len() > MAX_WORD || w.chars().any(char::is_control) {
                return Err(RuleError::new(format!(
                    "{}: words are 1..={MAX_WORD} characters",
                    r.id
                )));
            }
        }
    }
    Ok(rules)
}

/// A person's permission to decide for descendants of one run, bound to its session.
#[derive(Clone, Debug)]
pub(crate) struct Grant {
    pub id: String,
    pub holder_session: String,
    pub holder: String,
    pub kinds: Vec<String>,
    /// (prompt rule id, that rule's digest) pairs.
    pub rules: Vec<(String, String)>,
    pub choice: Choice,
    pub expires: Instant,
    pub expires_ms: u64,
    pub uses_left: Option<u32>,
    pub by: String,
    pub created_ms: u64,
    pub revoked: bool,
}

/// What the router knows of one blocked prompt.
pub(crate) struct Prompt<'a> {
    pub kind: &'a str,
    pub rule: &'a ScreenRule,
    /// More than one blocked rule matches the screen.
    pub ambiguous: bool,
    /// Spawn ancestors of the child: (session, agent name if it has one).
    pub ancestors: &'a [(String, Option<String>)],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decider {
    Rule(String),
    Grant(String),
}

/// Unattended answers need the rule author's opt-in, a prompt anchored as the last line of the
/// screen, exactly one blocked rule matching, and keys for the choice. Anything else is attention.
pub(super) fn may_decide(choice: Choice, p: &Prompt) -> bool {
    p.rule.auto && !p.rule.last_line.is_empty() && !p.ambiguous && !choice.keys(p.rule).is_empty()
}

/// The first user rule, else the first live grant of an ancestor, that decides this prompt.
pub(crate) fn decide(
    p: &Prompt,
    rules: &[PolicyRule],
    grants: &[Grant],
    now: Instant,
) -> Option<(Choice, Decider)> {
    for r in rules {
        let choice = Choice::parse(&r.decision)?;
        let hit = r.kind.as_deref().is_none_or(|k| k == p.kind)
            && r.rule.as_deref().is_none_or(|x| x == p.rule.id)
            && r.digest.as_deref().is_none_or(|d| d == p.rule.digest())
            && r.root
                .as_deref()
                .is_none_or(|n| p.ancestors.iter().any(|a| a.1.as_deref() == Some(n)));
        if hit && may_decide(choice, p) {
            return Some((choice, Decider::Rule(r.id.clone())));
        }
    }
    grants.iter().find_map(|g| {
        let hit = !g.revoked
            && g.expires > now
            && g.uses_left != Some(0)
            && p.ancestors.iter().any(|a| a.0 == g.holder_session)
            && (g.kinds.is_empty() || g.kinds.iter().any(|k| k == p.kind))
            && g.rules
                .iter()
                .any(|(id, d)| *id == p.rule.id && *d == p.rule.digest());
        (hit && may_decide(g.choice, p)).then(|| (g.choice, Decider::Grant(g.id.clone())))
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn screen_rule(id: &str, auto: bool, approve: &[&str], deny: &[&str]) -> ScreenRule {
        ScreenRule {
            id: id.into(),
            state: "blocked".into(),
            contains: vec![],
            last_line: vec!["allow? (y/n)".into()],
            last_line_contains: vec![],
            footer_count: None,
            tail: 25,
            confidence: "high".into(),
            approve_keys: approve.iter().map(|s| s.to_string()).collect(),
            deny_keys: deny.iter().map(|s| s.to_string()).collect(),
            selected: None,
            selected_rows: None,
            auto,
            wait: None,
            background_row: None,
            detail: None,
        }
    }
    fn grant(id: &str, holder: &str, rule: &ScreenRule, secs: u64) -> Grant {
        Grant {
            id: id.into(),
            holder_session: holder.into(),
            holder: String::new(),
            kinds: vec![],
            rules: vec![(rule.id.clone(), rule.digest())],
            choice: Choice::Approve,
            expires: Instant::now() + Duration::from_secs(secs),
            expires_ms: 0,
            uses_left: None,
            by: "p".into(),
            created_ms: 0,
            revoked: false,
        }
    }
    fn anc() -> Vec<(String, Option<String>)> {
        vec![
            ("s-lead".into(), Some("lead".into())),
            ("s-root".into(), None),
        ]
    }
    fn prompt<'a>(
        kind: &'a str,
        rule: &'a ScreenRule,
        anc: &'a [(String, Option<String>)],
    ) -> Prompt<'a> {
        Prompt {
            kind,
            rule,
            ambiguous: false,
            ancestors: anc,
        }
    }
    fn rules_for(rule: &ScreenRule, decision: &str, extra: &str) -> Vec<PolicyRule> {
        parse_rules(&format!(
            r#"[{{"id":"r","rule":"{}","digest":"{}","decision":"{decision}"{extra}}}]"#,
            rule.id,
            rule.digest()
        ))
        .unwrap()
    }

    #[test]
    fn rules_parse_and_an_approving_rule_must_name_its_prompt_and_digest() {
        assert!(parse_rules("").unwrap().is_empty());
        assert!(
            parse_rules(r#"[{"rule":"x","digest":"d","decision":"approve","kind":"kind-a"}]"#)
                .is_ok()
        );
        assert!(parse_rules(r#"[{"rule":"x","decision":"approve"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"approve"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"deny"}]"#).is_ok());
        assert!(parse_rules(r#"[{"decision":"yes","rule":"x"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"deny","extra":1}]"#).is_err());
        assert!(parse_rules("not json").is_err());
    }

    #[test]
    fn a_rule_beats_a_grant_and_a_grant_needs_a_live_ancestor() {
        let rule = screen_rule("ask", true, &["y", "Enter"], &["n", "Enter"]);
        let a = anc();
        let p = prompt("kind-a", &rule, &a);
        let rules = rules_for(&rule, "deny", "");
        let grants = [grant("g1", "s-lead", &rule, 60)];
        let now = Instant::now();
        let (c, d) = decide(&p, &rules, &grants, now).unwrap();
        assert_eq!((c, d), (Choice::Deny, Decider::Rule("r".into())));
        let (c, d) = decide(&p, &[], &grants, now).unwrap();
        assert_eq!((c, d), (Choice::Approve, Decider::Grant("g1".into())));
        let other = [grant("g2", "s-other", &rule, 60)];
        assert!(decide(&p, &[], &other, now).is_none());
        assert!(decide(&p, &[], &grants, now + Duration::from_secs(61)).is_none());
        let mut gone = grants.clone();
        gone[0].revoked = true;
        assert!(decide(&p, &[], &gone, now).is_none());
        gone[0].revoked = false;
        gone[0].uses_left = Some(0);
        assert!(decide(&p, &[], &gone, now).is_none());
        // a grant made for another rule or another digest of it does not cover this one
        let mut moved = grants.clone();
        moved[0].rules = vec![("ask".into(), "0000000000000000".into())];
        assert!(decide(&p, &[], &moved, now).is_none());
    }

    #[test]
    fn automation_needs_opt_in_an_anchor_one_matching_rule_and_keys() {
        let now = Instant::now();
        let a = anc();
        let base = screen_rule("ask", true, &["y"], &["n"]);
        let ok = |rule: &ScreenRule, ambiguous: bool| {
            let p = Prompt {
                kind: "k",
                rule,
                ambiguous,
                ancestors: &a,
            };
            decide(&p, &rules_for(&base, "approve", ""), &[], now).is_some()
        };
        assert!(ok(&base, false));
        assert!(!ok(&base, true), "ambiguous screens are attention");
        let mut no_opt_in = base.clone();
        no_opt_in.auto = false;
        assert!(!ok(&no_opt_in, false));
        let mut floating = base.clone();
        floating.last_line.clear();
        assert!(
            !ok(&floating, false),
            "an unanchored prompt is never automated"
        );
        let mut keyless = base.clone();
        keyless.approve_keys.clear();
        assert!(!ok(&keyless, false));
        // a redefined rule of the same id has another digest: the user rule no longer matches
        let mut redefined = base.clone();
        redefined.approve_keys = vec!["x".into()];
        assert!(!ok(&redefined, false));
    }

    #[test]
    fn root_and_kind_narrow_a_rule() {
        let rule = screen_rule("ask", true, &["y"], &[]);
        let now = Instant::now();
        let a = anc();
        let p = prompt("kind-a", &rule, &a);
        let by = |root: &str, kind: &str| {
            rules_for(
                &rule,
                "approve",
                &format!(r#","root":"{root}","kind":"{kind}""#),
            )
        };
        assert!(decide(&p, &by("lead", "kind-a"), &[], now).is_some());
        assert!(decide(&p, &by("nobody", "kind-a"), &[], now).is_none());
        assert!(decide(&p, &by("lead", "kind-b"), &[], now).is_none());
    }
}
