//! Opt-in, nonce-bound cooperative reply framing for a directly launched wrapper.
//! The parser observes PTY bytes only; it never alters the terminal stream.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;
use serde_json::{Value, json};

const MAX_REPLY: usize = 8 * 1024;
const PREFIX: &[u8] = b"[[seyal-reply:v1:";
const MAX_BUFFER: usize = MAX_REPLY + 256;
const CHALLENGE_TTL: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FrameError {
    InvalidNonce,
    Malformed,
    TooLarge,
    InvalidText,
}

#[derive(Default)]
pub(crate) struct Parser {
    bytes: Vec<u8>,
    done: bool,
}

impl Parser {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push(&mut self, nonce: &str, input: &[u8]) -> Result<Option<String>, FrameError> {
        if self.done || !valid_nonce(nonce) {
            return Err(FrameError::InvalidNonce);
        }
        self.bytes.extend_from_slice(input);
        if self.bytes.len() > MAX_BUFFER {
            return Err(FrameError::TooLarge);
        }
        let mut normalized = Vec::with_capacity(self.bytes.len());
        let mut at = 0;
        while at < self.bytes.len() {
            if self.bytes.get(at..at + 2) == Some(b"\r\n") {
                normalized.push(b'\n');
                at += 2;
            } else {
                normalized.push(self.bytes[at]);
                at += 1;
            }
        }
        self.bytes = normalized;
        let start = match self.bytes.windows(PREFIX.len()).position(|w| w == PREFIX) {
            Some(start) => start,
            None => {
                if self.bytes.len() > PREFIX.len() + 64 {
                    self.bytes.drain(..self.bytes.len() - PREFIX.len());
                }
                return Ok(None);
            }
        };
        if start > 0 {
            self.bytes.drain(..start);
        }
        let Some(header_end) = self.bytes.iter().position(|byte| *byte == b'\n') else {
            if self.bytes.len() > 128 {
                return Err(FrameError::Malformed);
            }
            return Ok(None);
        };
        let header =
            std::str::from_utf8(&self.bytes[..header_end]).map_err(|_| FrameError::Malformed)?;
        let header = header
            .strip_prefix("[[seyal-reply:v1:")
            .and_then(|h| h.strip_suffix("]]"))
            .ok_or(FrameError::Malformed)?;
        let (got_nonce, count) = header.split_once(':').ok_or(FrameError::Malformed)?;
        let count: usize = count.parse().map_err(|_| FrameError::Malformed)?;
        if got_nonce != nonce || count > MAX_REPLY {
            return Err(FrameError::Malformed);
        }
        let body_start = header_end + 1;
        let body_end = body_start.checked_add(count).ok_or(FrameError::TooLarge)?;
        if self.bytes.len() < body_end + 1 {
            return Ok(None);
        }
        let body = &self.bytes[body_start..body_end];
        if self.bytes[body_end] != b'\n' {
            return Err(FrameError::Malformed);
        }
        let tail = format!("\n[[/seyal-reply:v1:{nonce}]]\n");
        let tail_start = body_end;
        let needed = tail.len();
        if self.bytes.len() < tail_start + needed {
            return Ok(None);
        }
        if &self.bytes[tail_start..tail_start + needed] != tail.as_bytes() {
            return Err(FrameError::Malformed);
        }
        if self.bytes.len() != tail_start + needed {
            return Err(FrameError::Malformed);
        }
        if self.bytes[tail_start + needed..]
            .windows(PREFIX.len())
            .any(|w| w == PREFIX)
        {
            return Err(FrameError::Malformed);
        }
        let text = std::str::from_utf8(body).map_err(|_| FrameError::InvalidText)?;
        if text.chars().any(|c| c.is_control() && c != '\n')
            || text.contains("[[seyal-reply:v1:")
            || text.contains("[[/seyal-reply:v1:")
        {
            return Err(FrameError::InvalidText);
        }
        self.done = true;
        Ok(Some(text.to_string()))
    }
}

struct Pending {
    task_id: String,
    task_run_id: String,
    agent: String,
    run_id: String,
    session: String,
    generation: u64,
    profile_revision: String,
    peer: crate::runtime::state::SocketPeer,
    nonce: String,
    deadline: Instant,
    screen_epoch: Arc<std::sync::atomic::AtomicU64>,
    initial_epoch: u64,
    parser: Parser,
    reply: Option<String>,
}

impl Pending {
    fn scrub(&mut self) {
        self.nonce.clear();
        self.parser = Parser::new();
        self.reply = None;
    }
}

#[derive(Default)]
pub(crate) struct Registry {
    by_session: HashMap<String, Arc<Mutex<Pending>>>,
    // A session's highest issued turn survives payload expiry. Expiration scrubs the pending
    // challenge, but never makes the same generation eligible for a second nonce.
    issued: HashMap<String, u64>,
}

pub(crate) fn profile_fingerprint(kind: &super::manifest::KindManifest) -> Option<String> {
    if kind.screen_reply.as_ref()?.protocol != "seyal-frame-v1" {
        return None;
    }
    serde_json::to_string(kind)
        .ok()
        .map(|text| crate::work::sha256_hex(text.as_bytes()))
}

impl Runtime {
    /// A wrapper-only challenge. The action is useful as evidence only and has no authority over
    /// task state, approvals, or completion.
    pub(crate) fn x_screen_reply_challenge(self: &Arc<Self>, p: Value) -> CallResult {
        if self.pack_state("teamwork") == crate::packs::PackState::Off {
            return Err(err(
                "unavailable",
                "cooperative reply evidence is unavailable",
            ));
        }
        let peer = crate::runtime::state::socket_peer().ok_or_else(|| {
            err(
                "denied",
                "challenge requires an authenticated local socket peer",
            )
        })?;
        if !cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "freebsd"
        )) {
            return Err(err(
                "unsupported",
                "process start identity is unavailable on this platform",
            ));
        }
        if crate::platform::process::start_identity(peer.pid) != Some(peer.start) {
            return Err(err("denied", "socket peer process identity is stale"));
        }
        let occupants: Vec<_> = self
            .agents
            .locked()
            .values()
            .filter(|a| a.pane.is_some() && a.submission_generation > 0)
            .map(|a| {
                (
                    a.name.clone(),
                    a.run.id.clone(),
                    a.session.clone(),
                    a.kind.clone(),
                    a.submission_generation,
                )
            })
            .collect();
        let mut qualified = Vec::new();
        for candidate in occupants {
            let Some(session_obj) = self.sessions.locked().get(&candidate.2).cloned() else {
                continue;
            };
            if session_obj.pids().0 != Some(peer.pid) {
                continue;
            }
            let kind = self
                .ext
                .inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .manifest
                .active
                .manifest
                .kinds
                .get(&candidate.3)
                .cloned();
            let Some(kind) = kind else { continue };
            let Some(revision) = profile_fingerprint(&kind) else {
                continue;
            };
            let saved = self
                .x_per_of(&candidate.0, &candidate.2, |per| {
                    per.slots
                        .get::<super::team::TeamSlot>()
                        .is_some_and(|slot| {
                            slot.screen_reply_profile.as_deref() == Some(&revision)
                                && slot.screen_reply_peer.is_some_and(|saved| {
                                    saved.pid == peer.pid && saved.start == peer.start
                                })
                        })
                })
                .unwrap_or(false);
            if saved {
                qualified.push((candidate, session_obj, kind, revision));
            }
        }
        if qualified.len() != 1 {
            return Err(err(
                "denied",
                "socket peer is not one uniquely qualified live wrapper",
            ));
        }
        let (
            (registered_agent, registered_run, registered_session, _registered_kind, generation),
            session_obj,
            _kind_profile,
            profile_revision,
        ) = qualified.remove(0);
        let agent_name = p["agent"]
            .as_str()
            .ok_or_else(|| err("invalid_params", "agent is required"))?;
        let run_id = p["run_id"]
            .as_str()
            .ok_or_else(|| err("invalid_params", "run_id is required"))?;
        let task_id = p["task"]
            .as_str()
            .ok_or_else(|| err("invalid_params", "task is required"))?;
        if agent_name != registered_agent || run_id != registered_run || generation == 0 {
            return Err(err(
                "stale_submission",
                "requested run does not match the authenticated wrapper",
            ));
        }
        let session = registered_session.as_str();
        if self
            .x_per_of(agent_name, session, |per| {
                per.slots
                    .get::<super::team::TeamSlot>()
                    .and_then(|slot| slot.screen_reply_profile.clone())
            })
            .flatten()
            .as_deref()
            != Some(&profile_revision)
        {
            return Err(err(
                "unsupported",
                "the running process was not launched under this cooperative profile",
            ));
        }
        let bound_task = self.x_team(|team| {
            let mut matches = team
                .tasks
                .iter()
                .filter(|(_, task)| {
                    task.child == agent_name
                        && task.child_session == session
                        && task.status == "running"
                        && task.delivery == "delivered"
                        && task.ext.as_ref().is_some_and(|ext| {
                            ext.submission == Some(generation)
                                && ext.run_id.as_deref() == Some(run_id)
                        })
                })
                .map(|(id, task)| {
                    (
                        id.clone(),
                        task.ext.as_ref().and_then(|ext| ext.run_id.clone()),
                    )
                });
            let first = matches.next()?;
            (first.0 == task_id && matches.next().is_none()).then_some(first)
        });
        let Some((task_id, task_run_id)) = bound_task else {
            return Err(err(
                "stale_submission",
                "no unique active managed task matches this turn",
            ));
        };
        let task_run_id =
            task_run_id.ok_or_else(|| err("stale_submission", "task run identity is missing"))?;
        let nonce = crate::private::random_hex(16).map_err(|_| {
            err(
                "unavailable",
                "secure challenge nonce could not be generated",
            )
        })?;
        let screen_epoch = session_obj.screen_reply_epoch();
        let submitted_epoch = self.x_per_of(agent_name, session, |per| {
            per.slots
                .get::<super::team::TeamSlot>()
                .and_then(|slot| slot.screen_reply_submit.clone())
        });
        let Some((submitted_task, initial_epoch)) = submitted_epoch.flatten() else {
            return Err(err(
                "stale_submission",
                "the guarded input epoch is missing",
            ));
        };
        if submitted_task != task_id
            || screen_epoch.load(std::sync::atomic::Ordering::Relaxed) != initial_epoch
        {
            return Err(err(
                "stale_submission",
                "input changed after task admission",
            ));
        }
        let pending = Arc::new(Mutex::new(Pending {
            task_id: task_id.clone(),
            task_run_id,
            agent: agent_name.to_owned(),
            run_id: run_id.to_owned(),
            session: session.to_owned(),
            generation,
            profile_revision,
            peer,
            nonce: nonce.clone(),
            deadline: Instant::now() + CHALLENGE_TTL,
            parser: Parser::new(),
            reply: None,
            screen_epoch: screen_epoch.clone(),
            initial_epoch,
        }));
        {
            let mut registry = self
                .screen_replies
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let expired = registry.by_session.get(session).is_some_and(|old| {
                let mut old = old.lock().unwrap_or_else(|p| p.into_inner());
                if old.deadline <= Instant::now() {
                    old.scrub();
                    true
                } else {
                    false
                }
            });
            if expired {
                registry.by_session.remove(session);
            }
            if registry
                .issued
                .get(session)
                .is_some_and(|issued| *issued >= generation)
            {
                return Err(err(
                    "conflict",
                    "this submission has already used a challenge",
                ));
            }
            if registry.by_session.get(session).is_some_and(|old| {
                let old = old.lock().unwrap_or_else(|p| p.into_inner());
                old.deadline > Instant::now() && old.generation == generation
            }) {
                return Err(err(
                    "conflict",
                    "a challenge is already active for this turn",
                ));
            }
            registry.issued.insert(session.to_owned(), generation);
            registry
                .by_session
                .insert(session.to_owned(), pending.clone());
            let parser = pending.clone();
            session_obj.set_screen_reply_tap(Some(Box::new(move |bytes| {
                let mut state = parser.lock().unwrap_or_else(|p| p.into_inner());
                if Instant::now() >= state.deadline
                    || screen_epoch.load(std::sync::atomic::Ordering::Relaxed) != initial_epoch
                {
                    state.scrub();
                    return false;
                }
                if state.reply.is_some() {
                    state.scrub();
                    return false;
                }
                let nonce = state.nonce.clone();
                match state.parser.push(&nonce, bytes) {
                    Ok(Some(reply)) => {
                        state.reply = Some(reply);
                        true
                    }
                    Ok(None) => true,
                    Err(_) => {
                        state.scrub();
                        false
                    }
                }
            })));
        }
        Ok(
            json!({"nonce": nonce, "protocol": "seyal-frame-v1", "session": session, "generation": generation}),
        )
    }

    /// Takes a frame only after the independent task watcher has established settlement.
    pub(crate) fn take_screen_reply(
        &self,
        task_id: &str,
        agent: &str,
        run_id: &str,
        session: &str,
        generation: u64,
    ) -> Option<String> {
        let pending = {
            let mut registry = self
                .screen_replies
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let exact = registry.by_session.get(session).is_some_and(|pending| {
                let state = pending.lock().unwrap_or_else(|p| p.into_inner());
                state.task_id == task_id && state.generation == generation
            });
            if !exact {
                return None;
            }
            let pending = registry.by_session.remove(session)?;
            if let Some(session_obj) = self.sessions.locked().get(session).cloned() {
                session_obj.set_screen_reply_tap(None);
            }
            pending
        };
        let mut state = pending.lock().unwrap_or_else(|p| p.into_inner());
        if state.agent != agent
            || state.run_id != run_id
            || state.session != session
            || state.generation != generation
            || state.task_id != task_id
            || state.task_run_id != run_id
            || state.deadline <= Instant::now()
            || state.peer.pid == std::process::id()
            || crate::platform::process::start_identity(state.peer.pid) != Some(state.peer.start)
        {
            state.scrub();
            return None;
        }
        let current = self.agents.locked().get(agent).map(|a| {
            (
                a.run.id.clone(),
                a.session.clone(),
                a.kind.clone(),
                a.submission_generation,
                a.pane.is_some(),
            )
        })?;
        let launch_peer = self
            .x_per_of(agent, session, |per| {
                per.slots
                    .get::<super::team::TeamSlot>()
                    .and_then(|slot| slot.screen_reply_peer)
            })
            .flatten();
        if current.0 != run_id
            || current.1 != session
            || current.3 != generation
            || !current.4
            || launch_peer
                .is_none_or(|saved| saved.pid != state.peer.pid || saved.start != state.peer.start)
        {
            return None;
        }
        let session_obj = self.sessions.locked().get(session).cloned()?;
        if session_obj.pids().0 != Some(state.peer.pid) {
            return None;
        }
        let kind_profile = self
            .ext
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .manifest
            .active
            .manifest
            .kinds
            .get(&current.2)
            .cloned()?;
        if profile_fingerprint(&kind_profile).as_deref() != Some(&state.profile_revision)
            || state
                .screen_epoch
                .load(std::sync::atomic::Ordering::Relaxed)
                != state.initial_epoch
        {
            return None;
        }
        let reply = state.reply.clone();
        drop(state);
        let task_matches = self.x_team(|team| {
            team.tasks.get(task_id).is_some_and(|task| {
                task.child == agent
                    && task.child_session == session
                    && task.status == "running"
                    && task.delivery == "delivered"
                    && task.ext.as_ref().is_some_and(|ext| {
                        ext.submission == Some(generation) && ext.run_id.as_deref() == Some(run_id)
                    })
            })
        });
        task_matches.then_some(reply).flatten()
    }

    pub(crate) fn discard_screen_reply(&self, session: &str, generation: Option<u64>) {
        let mut registry = self
            .screen_replies
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let exact = registry.by_session.get(session).is_some_and(|pending| {
            generation.is_none_or(|expected| {
                pending.lock().unwrap_or_else(|p| p.into_inner()).generation == expected
            })
        });
        if generation.is_none() {
            registry.issued.remove(session);
        }
        if exact {
            if let Some(pending) = registry.by_session.remove(session) {
                pending
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .scrub();
            }
            if let Some(session_obj) = self.sessions.locked().get(session).cloned() {
                session_obj.set_screen_reply_tap(None);
            }
        }
    }

    /// Removes expired frame payload while retaining the per-session one-use generation marker.
    pub(crate) fn expire_screen_reply(&self, session: &str, generation: u64) {
        let mut registry = self
            .screen_replies
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let expired = registry.by_session.get(session).is_some_and(|pending| {
            let mut state = pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.generation == generation && state.deadline <= Instant::now() {
                state.scrub();
                true
            } else {
                false
            }
        });
        if expired {
            registry.by_session.remove(session);
            if let Some(session_obj) = self.sessions.locked().get(session).cloned() {
                session_obj.set_screen_reply_tap(None);
            }
        }
    }
}

fn valid_nonce(nonce: &str) -> bool {
    nonce.len() == 32
        && nonce
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_nonce() -> String {
        crate::private::random_hex(16).expect("test nonce randomness")
    }

    #[test]
    fn parses_split_frame_and_normalizes_crlf() {
        let nonce = fresh_nonce();
        let frame =
            format!("[[seyal-reply:v1:{nonce}:5]]\r\nhello\r\n[[/seyal-reply:v1:{nonce}]]\r\n");
        let bytes = frame.as_bytes();
        let mut parser = Parser::new();
        assert!(parser.push(&nonce, &bytes[..17]).unwrap().is_none());
        assert_eq!(
            parser.push(&nonce, &bytes[17..]).unwrap().as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn rejects_mismatch_controls_and_declared_overflow() {
        let nonce = fresh_nonce();
        let mut wrong_nonce = nonce.clone();
        wrong_nonce.replace_range(0..1, if nonce.starts_with('0') { "1" } else { "0" });
        let mut parser = Parser::new();
        let mismatch =
            format!("[[seyal-reply:v1:{nonce}:1]]\nx\n[[/seyal-reply:v1:{wrong_nonce}]]\n");
        assert_eq!(
            parser.push(&nonce, mismatch.as_bytes()),
            Err(FrameError::Malformed)
        );
        let mut parser = Parser::new();
        let control = format!("[[seyal-reply:v1:{nonce}:1]]\n\x01\n[[/seyal-reply:v1:{nonce}]]\n");
        assert_eq!(
            parser.push(&nonce, control.as_bytes()),
            Err(FrameError::InvalidText)
        );
        let mut parser = Parser::new();
        let overflow = format!("[[seyal-reply:v1:{nonce}:8193]]\n");
        assert_eq!(
            parser.push(&nonce, overflow.as_bytes()),
            Err(FrameError::Malformed)
        );
    }

    #[test]
    fn rejects_duplicate_or_trailing_frames_and_unbounded_chunks() {
        let nonce = fresh_nonce();
        let one = format!("[[seyal-reply:v1:{nonce}:1]]\nx\n[[/seyal-reply:v1:{nonce}]]\n");
        let duplicate = format!("{one}{one}");
        assert_eq!(
            Parser::new().push(&nonce, duplicate.as_bytes()),
            Err(FrameError::Malformed)
        );
        let trailing = format!("{one}other");
        assert_eq!(
            Parser::new().push(&nonce, trailing.as_bytes()),
            Err(FrameError::Malformed)
        );
        assert_eq!(
            Parser::new().push(&nonce, &vec![b'x'; MAX_BUFFER + 1]),
            Err(FrameError::TooLarge)
        );
    }

    #[test]
    fn challenge_refuses_callers_without_kernel_peer_identity() {
        let rt = crate::runtime::Runtime::new();
        let teamwork_off = rt.pack_state("teamwork") == crate::packs::PackState::Off;
        let result = crate::runtime::state::with_socket_peer(None, || {
            rt.x_screen_reply_challenge(serde_json::json!({
                "agent":"worker", "run_id":"run-1", "task":"task-1"
            }))
        });
        assert_eq!(
            result.unwrap_err().code,
            if teamwork_off {
                "unavailable"
            } else {
                "denied"
            }
        );
    }

    #[test]
    fn unscoped_discard_releases_tombstone_even_after_payload_was_consumed() {
        let rt = crate::runtime::Runtime::new();
        rt.screen_replies
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .issued
            .insert("closed-session".into(), 7);
        rt.discard_screen_reply("closed-session", None);
        assert!(
            !rt.screen_replies
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .issued
                .contains_key("closed-session")
        );
    }

    #[test]
    fn expiry_scrubs_pending_payload_without_a_followup_input() {
        let rt = crate::runtime::Runtime::new();
        let nonce = fresh_nonce();
        let epoch = Arc::new(std::sync::atomic::AtomicU64::new(4));
        let pending = Arc::new(Mutex::new(Pending {
            task_id: "task-1".into(),
            task_run_id: "run-1".into(),
            agent: "worker".into(),
            run_id: "run-1".into(),
            session: "closed-session".into(),
            generation: 7,
            profile_revision: "profile".into(),
            peer: crate::runtime::state::SocketPeer {
                pid: 1,
                start: (1, 1),
            },
            nonce,
            deadline: Instant::now() - std::time::Duration::from_secs(1),
            screen_epoch: epoch,
            initial_epoch: 4,
            parser: Parser::new(),
            reply: Some("private reply".into()),
        }));
        let mut registry = rt.screen_replies.lock().unwrap_or_else(|p| p.into_inner());
        registry.issued.insert("closed-session".into(), 7);
        registry
            .by_session
            .insert("closed-session".into(), pending.clone());
        drop(registry);

        rt.expire_screen_reply("closed-session", 7);

        let pending = pending.lock().unwrap_or_else(|p| p.into_inner());
        assert!(pending.nonce.is_empty());
        assert!(pending.reply.is_none());
        assert!(
            rt.screen_replies
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .issued
                .contains_key("closed-session")
        );
    }

    #[test]
    fn isolated_fixture_runtime_is_the_first_socket_candidate() {
        let runtime =
            std::env::temp_dir().join(format!("seyal-frame-runtime-{}", std::process::id()));
        let home = std::env::temp_dir().join(format!("seyal-frame-home-{}", std::process::id()));
        let var = |key: &str| match key {
            "XDG_RUNTIME_DIR" => Some(runtime.clone().into_os_string()),
            "HOME" => Some(home.clone().into_os_string()),
            _ => None,
        };
        let candidates = seyal_client::socket::candidates_in(&seyal_client::socket::Env {
            var: &var,
            uid: 501,
            macos: cfg!(target_os = "macos"),
            run_user_root: std::path::PathBuf::from("/run/user"),
            is_dir: &|_| false,
        });
        assert!(candidates[0].starts_with(&runtime));
        assert!(!candidates[0].starts_with(&home));
    }
}
