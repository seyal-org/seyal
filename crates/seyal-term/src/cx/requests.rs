//! Which request a reply answers. A reply of the window's action queue names no request, so
//! what asked sends its identity along with the launch and gets it back on the reply: a late
//! answer is then never shown, or acted on, as another request's.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

/// The reply's key for what was asked.
const ASKED: &str = "cx_asked";

/// A number no other request of this window has, across cards and reopened views.
pub(in crate::app) fn next() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What goes with request `n` of `owner`.
pub(in crate::app) fn tag(owner: &str, n: u64) -> Value {
    json!({"owner": owner, "n": n})
}

/// The key of a reply that is not an object (a list), once what was asked is put beside it.
const LIST: &str = "cx_list";

/// Puts what was asked on the reply.
pub(in crate::app) fn attach(reply: &mut Value, asked: &Value) {
    if asked.is_null() {
        return;
    }
    if !reply.is_object() {
        *reply = json!({LIST: reply.take()});
    }
    if let Some(object) = reply.as_object_mut() {
        object.insert(ASKED.to_owned(), asked.clone());
    }
}

/// What Core answered, a list taken out from beside what was asked.
pub(in crate::app) fn body(reply: &Value) -> &Value {
    reply.get(LIST).unwrap_or(reply)
}

/// What `reply` was asked with.
pub(in crate::app) fn asked(reply: &Value) -> &Value {
    &reply[ASKED]
}

/// Whether `reply` answers request `n` of `owner`. Every launch of the window is tagged; only a
/// test's hand-made reply has no tag, and it stands for whatever is waiting.
pub(in crate::app) fn answers(reply: &Value, owner: &str, n: u64) -> bool {
    match asked(reply) {
        Value::Null => cfg!(test),
        asked => asked["owner"] == owner && asked["n"] == n,
    }
}
