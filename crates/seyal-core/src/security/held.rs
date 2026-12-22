//! The grants of other machines that hold connections or work on this one (F08): `core.restrict
//! {grant}` names one, `token.revoke` ends it, and it stands like a token of this machine until
//! then or until it expires. See `remote::grants` for the side that names and ends them.

use std::collections::{HashMap, VecDeque};

use super::token::MAX_TTL_SECS;
use crate::{proto::ErrorBody, runtime::err};

/// How the id of another machine's grant starts; a token of this one is `t<number>`.
const PREFIX: &str = "remote:";
pub(crate) const ID_BYTES: usize = 16;
/// Most known at a time, and most ended ones remembered.
const MAX_HELD: usize = 1024;
const MAX_ENDED: usize = 1024;

/// The id made from `random` (hex of [`ID_BYTES`] bytes).
pub(crate) fn remote_id(random: &str) -> String {
    format!("{PREFIX}{random}")
}

/// Whether `id` names a grant of another machine.
pub(crate) fn is_remote(id: &str) -> bool {
    id.strip_prefix(PREFIX)
        .is_some_and(|x| x.len() == ID_BYTES * 2 && x.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The grants of other machines that hold connections or work here.
#[derive(Default)]
pub(crate) struct Held {
    /// By id, with the time the grant expires.
    live: HashMap<String, u64>,
    /// Ended ones, oldest first: a call still under way when its grant ended comes too late.
    ended: VecDeque<String>,
}

impl Held {
    pub(crate) fn stands(&self, id: &str, at: u64) -> bool {
        self.live.get(id).is_some_and(|until| at < *until)
    }

    /// `ttl` is what the grant has left. One without an expiry (`mcp.grant`) stands for the longest
    /// a token may, counted from its last call: that machine may never be heard of again.
    pub(crate) fn hold(&mut self, id: &str, ttl: Option<u64>, at: u64) -> Result<(), ErrorBody> {
        if self.ended.iter().any(|e| e == id) {
            return Err(err(
                "auth_failed",
                "the grant this call was made under has ended",
            ));
        }
        self.live.retain(|_, until| at < *until);
        if self.live.len() >= MAX_HELD && !self.live.contains_key(id) {
            return Err(err("busy", "too many grants of other machines"));
        }
        let until = at.saturating_add(ttl.map_or(MAX_TTL_SECS, |t| t.min(MAX_TTL_SECS)));
        self.live.insert(id.into(), until);
        Ok(())
    }

    /// When `id` expires.
    pub(crate) fn until(&self, id: &str) -> Option<u64> {
        self.live.get(id).copied()
    }

    /// Ends `id`, also one not seen yet: its first call may still be on the way. False when it had
    /// ended before.
    pub(crate) fn end(&mut self, id: &str) -> bool {
        self.live.remove(id);
        if self.ended.iter().any(|e| e == id) {
            return false;
        }
        if self.ended.len() >= MAX_ENDED {
            self.ended.pop_front();
        }
        self.ended.push_back(id.into());
        true
    }

    /// Ends every one; returns their ids.
    pub(crate) fn end_all(&mut self) -> Vec<String> {
        let ids: Vec<String> = self.live.keys().cloned().collect();
        for id in &ids {
            self.end(id);
        }
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: usize) -> String {
        remote_id(&format!("{n:032x}"))
    }

    #[test]
    fn a_held_grant_stands_until_it_expires_or_is_ended_and_never_again() {
        let mut h = Held::default();
        assert!(!h.stands(&id(1), 10), "one never seen");
        h.hold(&id(1), Some(5), 10).unwrap();
        assert!(h.stands(&id(1), 14) && !h.stands(&id(1), 15));
        // Expired is not ended: a call under a renewed lifetime holds it again.
        h.hold(&id(1), Some(5), 20).unwrap();
        assert!(h.end(&id(1)) && !h.end(&id(1)));
        assert!(!h.stands(&id(1), 20));
        assert_eq!(
            h.hold(&id(1), None, 20).unwrap_err().code,
            "auth_failed",
            "a call that arrives after the end"
        );
        // Ended before its first call arrived.
        assert!(h.end(&id(2)));
        assert_eq!(h.hold(&id(2), None, 20).unwrap_err().code, "auth_failed");
        h.hold(&id(3), None, 20).unwrap();
        assert!(h.stands(&id(3), 19 + MAX_TTL_SECS));
        assert!(!h.stands(&id(3), 20 + MAX_TTL_SECS), "none is for ever");
        h.hold(&id(3), None, 30).unwrap();
        assert!(h.stands(&id(3), 20 + MAX_TTL_SECS), "each call renews it");
        assert_eq!(h.end_all(), [id(3)]);
        assert!(!h.stands(&id(3), 20));
    }

    #[test]
    fn both_tables_are_bounded() {
        let mut h = Held::default();
        for n in 0..MAX_HELD {
            h.hold(&id(n), Some(5), 10).unwrap();
        }
        assert_eq!(h.hold(&id(MAX_HELD), None, 10).unwrap_err().code, "busy");
        h.hold(&id(0), Some(5), 10).unwrap();
        h.hold(&id(MAX_HELD), None, 15).unwrap();
        for n in 0..MAX_ENDED * 2 {
            h.end(&id(n));
        }
        assert_eq!(h.ended.len(), MAX_ENDED);
    }

    #[test]
    fn only_an_id_made_for_another_machine_names_a_remote_grant() {
        assert!(is_remote(&id(7)));
        for other in ["t1", "remote:", "remote:t1", "@mcp-opt-in:1", ""] {
            assert!(!is_remote(other), "{other}");
        }
    }
}
