use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};

use super::{
    MAX_LINE, TranscriptProfile, at, check_session_header, open_confined, resolve_roots, tail,
};
use crate::{
    agent::{Agent, State, TranscriptRef},
    agents::{
        launch::resume_id_ok,
        manifest::{ActiveMarker, HookProfile, TranscriptOutcomeProfile},
    },
    runtime::{CallResult, Runtime},
    sync::LockExt,
};

const MAX_PENDING: usize = 4;
const ATTEMPTS: usize = 16;
const RETRY: Duration = Duration::from_millis(50);
static PENDING: AtomicUsize = AtomicUsize::new(0);

struct Slot;

impl Slot {
    fn acquire() -> Option<Self> {
        PENDING
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_PENDING).then_some(count + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct OutcomeGuard {
    marker: ActiveMarker,
    report: Option<(u64, std::time::Instant)>,
    generation: u64,
}

pub(crate) type PaneReportOccupant<'a> = (
    &'a str,
    &'a str,
    std::time::Instant,
    Option<PaneHookIdentity>,
);

pub(crate) struct PaneHookIdentity {
    pub kind: String,
    pub session: Option<String>,
    pub malformed_session: bool,
    pub transcript: Option<TranscriptRef>,
    /// For a file profile that binds by header, whether the file was ready at hook time.
    pub header_bound: Option<bool>,
    pub outcome_guard: Option<OutcomeGuard>,
}

fn read_outcome(
    path: &str,
    profile: &TranscriptProfile,
    recipe: &TranscriptOutcomeProfile,
    home: Option<&Path>,
    session: &str,
    anchor: &str,
) -> Option<State> {
    let mut file = open_confined(path, &resolve_roots(&profile.roots, home)).ok()?;
    check_session_header(&mut file, profile, Some(session)).ok()?;
    let bytes = tail(&mut file).ok()?;
    match_outcome(&bytes, recipe, anchor)
}

/// Read only the newest outcome and require its link to the exact Stop message. For a
/// rejection without an answer, the anchored notice must instead name the rejected turn.
fn match_outcome(bytes: &[u8], recipe: &TranscriptOutcomeProfile, anchor: &str) -> Option<State> {
    let end = bytes.iter().rposition(|&b| b == b'\n')?;
    let mut records = bytes[..end]
        .rsplit(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            (line.len() <= MAX_LINE)
                .then(|| serde_json::from_slice::<Value>(line).ok())
                .flatten()
        });
    let outcome = loop {
        let record = records.next()??;
        if at(&record, &recipe.anchor_id).and_then(Value::as_str) == Some(anchor)
            || at(&record, &recipe.started.path).and_then(Value::as_str)
                == Some(&recipe.started.equals)
        {
            return None;
        }
        if at(&record, &recipe.record.path).and_then(Value::as_str) == Some(&recipe.record.equals) {
            break record;
        }
    };
    let reason = at(&outcome, &recipe.reason)?.as_str()?;
    let failed = recipe.failed.iter().any(|registered| registered == reason);
    let answer = at(&outcome, &recipe.answer_id);
    let linked = match answer {
        Some(answer) => answer.as_str() == Some(anchor),
        None if failed => {
            // The log's Stop receipt immediately follows the anchored rejection notice.
            let receipt = records.next()??;
            let notice = records.next()??;
            let turn = at(&outcome, &recipe.turn_id)?.as_str()?;
            resume_id_ok(turn)
                && at(&receipt, &recipe.anchor_parent).and_then(Value::as_str) == Some(anchor)
                && at(&notice, &recipe.anchor_id).and_then(Value::as_str) == Some(anchor)
                && at(&notice, &recipe.anchor_parent).and_then(Value::as_str) == Some(turn)
        }
        None => false,
    };
    if !linked {
        return None;
    }
    if failed {
        return Some(State::Failed);
    }
    (reason == recipe.completed
        && at(&outcome, &recipe.completed_when.path).and_then(Value::as_str)
            == Some(&recipe.completed_when.equals))
    .then_some(State::Idle)
}

impl Runtime {
    pub(crate) fn outcome_is_current(
        &self,
        agent: &Agent,
        occupant: Option<&PaneReportOccupant<'_>>,
    ) -> bool {
        let Some(identity) = occupant.and_then(|(_, _, _, hook)| hook.as_ref()) else {
            return true;
        };
        let Some(guard) = &identity.outcome_guard else {
            return true;
        };
        agent.kind == identity.kind
            && agent.submission_generation == guard.generation
            && agent.report.as_ref().map(|report| (report.id, report.at)) == guard.report
            && agent
                .transcript_session()
                .is_none_or(|id| identity.session.as_deref() == Some(id))
            && self.x_inner(|inner| inner.manifest.active_marker == guard.marker)
    }

    /// Let the provider finish writing after its synchronous hook returns. The bounded worker
    /// carries only a pane-authenticated receipt, and applies through the usual report path.
    pub(crate) fn queue_transcript_outcome(
        self: &Arc<Self>,
        pane: &str,
        kind: &str,
        event: &str,
        raw_fields: &Value,
        fields: &Value,
        hooks: &HookProfile,
    ) -> Option<CallResult> {
        let (profile, marker) = self.x_inner(|inner| {
            let kind = inner.manifest.active.kind(kind)?;
            let profile = kind.transcript.as_ref()?;
            if profile.outcome.as_ref()?.event != event || kind.hooks.as_ref()? != hooks {
                return None;
            }
            Some((profile.clone(), inner.manifest.active_marker.clone()))
        })?;
        let outcome = profile.outcome.clone()?;
        let receipt = || {
            let provider_session = fields.get(hooks.session_field.as_ref()?)?.as_str()?;
            let anchor = raw_fields.get(&outcome.anchor_field)?.as_str()?;
            if !resume_id_ok(provider_session) || !resume_id_ok(anchor) {
                return None;
            }
            let path = crate::hooks::transcript_field_value(hooks, fields)?;
            let session = self.caller_pane_token_session()?;
            let agents = self.agents.locked();
            let agent = agents.values().find(|agent| {
                agent.session == session
                    && agent.kind == kind
                    && agent.pane.as_deref() == Some(pane)
            })?;
            if agent
                .transcript_session()
                .is_some_and(|id| id != provider_session)
            {
                return None;
            }
            let guard = OutcomeGuard {
                marker,
                report: agent.report.as_ref().map(|report| (report.id, report.at)),
                generation: agent.submission_generation,
            };
            Some((
                session,
                agent.name.clone(),
                agent.created,
                provider_session.to_owned(),
                anchor.to_owned(),
                path,
                guard,
            ))
        };
        let Some((session, name, created, provider_session, anchor, path, guard)) = receipt()
        else {
            return Some(Ok(
                json!({"applied": false, "reason": "unbound transcript outcome"}),
            ));
        };
        let Some(slot) = Slot::acquire() else {
            return Some(Ok(
                json!({"applied": false, "reason": "transcript outcome checks are busy"}),
            ));
        };
        let caller = crate::access::ambient();
        let token = caller.as_ref().and_then(|caller| caller.token.clone());
        let pane = pane.to_owned();
        let named = TranscriptRef {
            kind: kind.to_owned(),
            path,
        };
        let weak = Arc::downgrade(self);
        self.life.spawn("hook-outcome", move |life| {
            let _slot = slot;
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            for _ in 0..ATTEMPTS {
                if !life.sleep(RETRY) {
                    return;
                }
                let Some(rt) = weak.upgrade() else { return };
                if token.as_deref().is_some_and(|id| !rt.grant_alive(id)) {
                    return;
                }
                let Some(state) = read_outcome(
                    &named.path,
                    &profile,
                    &outcome,
                    home.as_deref(),
                    &provider_session,
                    &anchor,
                ) else {
                    continue;
                };
                let Ok(admission) = life.admit() else { return };
                let _scope = admission.enter();
                let apply = || {
                    crate::access::with_caller(caller, || {
                        if rt.caller_pane_token_session().as_deref() != Some(&session) {
                            return;
                        }
                        let identity = PaneHookIdentity {
                            kind: named.kind.clone(),
                            session: Some(provider_session),
                            malformed_session: false,
                            transcript: Some(named),
                            header_bound: Some(true),
                            outcome_guard: Some(guard),
                        };
                        let _ = rt.apply_agent_report(
                            json!({"agent": name, "state": state}),
                            Some((&pane, &session, created, Some(identity))),
                        );
                    })
                };
                if let Some(id) = token.as_deref() {
                    let _ = rt.with_grant_effect(id, apply);
                } else {
                    apply();
                }
                return;
            }
        });
        Some(Ok(
            json!({"applied": false, "reason": "transcript outcome pending"}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_hook_override_keeps_its_file_transcript() {
        let mut store = crate::agents::manifest::Store::default();
        let (kind, profile) = store
            .active
            .manifest
            .kinds
            .iter()
            .find(|(_, profile)| {
                profile
                    .transcript
                    .as_ref()
                    .is_some_and(|t| t.outcome.is_some())
            })
            .unwrap();
        let kind = kind.clone();
        let mut hooks = profile.hooks.clone().unwrap();
        hooks.session_field = None;
        let root = profile.transcript.as_ref().unwrap().roots.clone();
        let overlay =
            json!({"version":1,"kinds":{(&kind):{"command": profile.command, "hooks":hooks}}});
        store.load(&overlay.to_string(), "test", None).unwrap();
        let inherited = store.active.manifest.kinds[&kind]
            .transcript
            .as_ref()
            .unwrap();
        assert_eq!(inherited.roots, root);
        assert!(inherited.outcome.is_none());
        assert!(inherited.session_path.is_none());
    }

    #[test]
    fn an_old_outcome_is_unavailable_once_a_newer_turn_starts() {
        let manifest = crate::agents::manifest::Manifest::builtin();
        let (kind, recipe) = manifest
            .kinds
            .iter()
            .find_map(|(kind, profile)| {
                Some((kind, profile.transcript.as_ref()?.outcome.as_ref()?))
            })
            .unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/agents")
            .join(kind)
            .join("outcomes/completed.jsonl");
        let mut records = std::fs::read(fixture).unwrap();
        assert_eq!(
            match_outcome(&records, recipe, "fixture-anchor"),
            Some(State::Idle)
        );
        let newer = recipe.started.path.iter().rev().fold(
            json!(recipe.started.equals),
            |value, key| json!({(key): value}),
        );
        records.extend_from_slice(&serde_json::to_vec(&newer).unwrap());
        records.push(b'\n');
        assert_eq!(match_outcome(&records, recipe, "fixture-anchor"), None);
    }
}
