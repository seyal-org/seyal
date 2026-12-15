//! Connection log (SEC-015): who connected, how narrowly, how much they did and how often they
//! were refused. Records hold counts and times only, never request params or results, so the log
//! can go into a diagnostics bundle without carrying secrets. Bounded: live connections are
//! capped by the server, finished ones keep the most recent `MAX_RECENT`.

use std::{collections::HashMap, collections::VecDeque, sync::Mutex};

use serde::Serialize;
use serde_json::{Value, json};

const MAX_RECENT: usize = 64;

#[derive(Clone, Serialize, Default)]
pub struct Conn {
    pub id: String,
    pub since_ms: u64,
    pub peer_uid: Option<u32>,
    pub scopes: Vec<String>,
    /// Restricted to named sessions/panes/hosts (counts only).
    pub targets: [usize; 3],
    pub token_subject: Option<String>,
    pub calls: u64,
    pub denied: u64,
    pub errors: u64,
    pub last_call_ms: u64,
    pub closed_ms: Option<u64>,
    pub close_reason: Option<String>,
}

#[derive(Default)]
pub struct ConnLog {
    live: Mutex<HashMap<String, Conn>>,
    recent: Mutex<VecDeque<Conn>>,
}

impl ConnLog {
    pub fn open(&self, c: Conn) {
        self.live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(c.id.clone(), c);
    }

    pub fn update(&self, id: &str, f: impl FnOnce(&mut Conn)) {
        if let Some(c) = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(id)
        {
            f(c);
        }
    }

    pub fn close(&self, id: &str, reason: &str, at_ms: u64) {
        let Some(mut c) = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
        else {
            return;
        };
        c.closed_ms = Some(at_ms);
        c.close_reason = Some(reason.into());
        let mut r = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        if r.len() >= MAX_RECENT {
            r.pop_front();
        }
        r.push_back(c);
    }

    pub fn view(&self) -> Value {
        let mut live: Vec<Conn> = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        live.sort_by_key(|c| c.since_ms);
        let recent: Vec<Conn> = self
            .recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect();
        json!({"live": live, "recent": recent, "recent_limit": MAX_RECENT,
            "note": "counts and times only; request contents are never logged. Same-user clients only (other users are refused before they get here)"})
    }
}

impl crate::runtime::Runtime {
    /// Who a token was issued to, for the connection log.
    pub(crate) fn token_subject(&self, id: &str) -> Option<String> {
        self.rx
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.subject.clone())
    }
}
