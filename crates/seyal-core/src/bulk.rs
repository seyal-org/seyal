//! Bulk input in bounded chunks (F10). A paste or other large input never travels in one control
//! frame: the owner opens a transfer (`bulk.transfer begin`), sends numbered chunks, closes it
//! (`end`) and then names it in the action that consumes it (`session.paste {bulk}`).
//!
//! - Ordering: a chunk must carry exactly the next sequence number. A repeated one is
//!   `duplicate_chunk` (nothing changes), a skipped one `missing_chunk` (names the expected one).
//! - Size: the declared total is capped per kind, every chunk is at most `BULK_CHUNK_BYTES`, and
//!   the bytes received can never pass the declared total (the transfer is then discarded).
//! - Budgets: a few open transfers per owner and a process-wide byte budget (the declared totals).
//! - Ownership and cleanup: only the connection that opened a transfer can use it; it is dropped
//!   when that connection closes, when cancelled, when consumed, or after `IDLE_SECS` untouched.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};
use seyal_protocol::{limits::BULK_CHUNK_BYTES, screen_sync::b64_decode};

use crate::runtime::{ActionSpec, CallResult, Runtime, err, params};
use crate::sync::LockExt;

pub const SPECS: &[ActionSpec] = &[ActionSpec {
    name: "bulk.transfer",
    description: "Upload large input in bounded chunks: op begin {kind:paste|attachment, total}, chunk {bulk, seq, data:base64}, end {bulk}, cancel {bulk}; then name the bulk in the consuming action (session.paste {session, bulk})",
    scope: "input",
    params: "{op:begin|chunk|end|cancel, kind?:paste|attachment, total?, bulk?, seq?, data?}",
}];

pub fn handles(m: &str) -> bool {
    m == "bulk.transfer"
}

/// Largest total of a `paste` transfer: the paste ceiling (1 MiB, measured in `docs/limits.md`).
pub const MAX_PASTE_TOTAL: usize = 1024 * 1024;
/// Largest total of an `attachment` transfer: the attachment ceiling (8 MiB). A test pins both
/// to the constants of the actions that consume them.
pub const MAX_ATTACHMENT_TOTAL: usize = 8 * 1024 * 1024;
/// Open transfers one owner may hold.
pub const MAX_PER_OWNER: usize = 4;
/// Declared bytes of all open transfers of the process.
pub const STORE_BUDGET: usize = 32 * 1024 * 1024;
/// A transfer untouched this long is dropped.
pub const IDLE_SECS: u64 = 120;

struct Transfer {
    owner: (usize, String),
    kind: String,
    total: usize,
    next: u64,
    data: Vec<u8>,
    done: bool,
    touched: Instant,
}

#[derive(Default)]
struct Store {
    next_id: u64,
    open: HashMap<String, Transfer>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

fn owner_of(rt: &Arc<Runtime>) -> (usize, String) {
    let client = crate::runtime::state::current_ctx()
        .and_then(|c| c["client"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "embedded".into());
    (Arc::as_ptr(rt) as usize, client)
}

fn sweep(store: &mut Store) {
    let idle = Duration::from_secs(IDLE_SECS);
    store.open.retain(|_, t| t.touched.elapsed() < idle);
}

/// Drops every transfer `client` of `rt` left open (its connection closed).
pub(crate) fn drop_owner(rt: &Arc<Runtime>, client: &str) {
    let key = (Arc::as_ptr(rt) as usize, client.to_owned());
    STORE.locked().open.retain(|_, t| t.owner != key);
}

/// Open transfers of this runtime (for tests and diagnostics).
pub fn open_count(rt: &Arc<Runtime>) -> usize {
    let p = Arc::as_ptr(rt) as usize;
    STORE
        .locked()
        .open
        .values()
        .filter(|t| t.owner.0 == p)
        .count()
}

/// Takes a finished transfer of `kind` out of the store. Not found, not yours, not finished or of
/// another kind are all `not_found`/typed errors; nothing is consumed on failure except that a
/// finished transfer of the right owner is always removed once named.
pub(crate) fn take(
    rt: &Arc<Runtime>,
    id: &str,
    kind: &str,
) -> Result<Vec<u8>, seyal_protocol::ErrorBody> {
    let owner = owner_of(rt);
    let mut store = STORE.locked();
    sweep(&mut store);
    match store.open.get(id) {
        Some(t) if t.owner == owner && t.kind == kind => {
            if !t.done {
                return Err(err("incomplete", "the bulk transfer has not been ended"));
            }
        }
        _ => return Err(err("not_found", format!("no bulk transfer {id} of yours"))),
    }
    store
        .open
        .remove(id)
        .map(|t| t.data)
        .ok_or_else(|| err("not_found", "no such bulk transfer"))
}

#[derive(Deserialize)]
struct Args {
    op: String,
    kind: Option<String>,
    total: Option<usize>,
    bulk: Option<String>,
    seq: Option<u64>,
    data: Option<String>,
}

impl Runtime {
    pub(crate) fn bulk_call(self: &Arc<Self>, p: Value) -> CallResult {
        let a: Args = params(p)?;
        let owner = owner_of(self);
        let mut store = STORE.locked();
        sweep(&mut store);
        let need = |v: &Option<String>| {
            v.clone()
                .ok_or_else(|| err("invalid_params", "missing bulk"))
        };
        match a.op.as_str() {
            "begin" => {
                let kind = a.kind.unwrap_or_else(|| "paste".into());
                let cap = match kind.as_str() {
                    "paste" => MAX_PASTE_TOTAL,
                    "attachment" => MAX_ATTACHMENT_TOTAL,
                    _ => return Err(err("invalid_params", format!("unknown bulk kind {kind}"))),
                };
                let total = a
                    .total
                    .filter(|t| *t > 0)
                    .ok_or_else(|| err("invalid_params", "total must be at least 1"))?;
                if total > cap {
                    return Err(err(
                        "too_large",
                        format!("a {kind} transfer is at most {cap} bytes (asked {total})"),
                    ));
                }
                if store.open.values().filter(|t| t.owner == owner).count() >= MAX_PER_OWNER {
                    return Err(err(
                        "busy",
                        format!("at most {MAX_PER_OWNER} open transfers per client"),
                    ));
                }
                let declared: usize = store.open.values().map(|t| t.total).sum();
                if declared + total > STORE_BUDGET {
                    return Err(err(
                        "busy",
                        "the service holds as many bulk bytes as it allows",
                    ));
                }
                store.next_id += 1;
                let id = format!("b{}", store.next_id);
                store.open.insert(
                    id.clone(),
                    Transfer {
                        owner,
                        kind,
                        total,
                        next: 0,
                        // Exactly the declared total, which the process budget already counts.
                        data: Vec::with_capacity(total),
                        done: false,
                        touched: Instant::now(),
                    },
                );
                Ok(json!({"bulk": id, "chunk_bytes": BULK_CHUNK_BYTES, "next": 0}))
            }
            "chunk" => {
                let id = need(&a.bulk)?;
                let seq = a.seq.ok_or_else(|| err("invalid_params", "missing seq"))?;
                let data = a
                    .data
                    .ok_or_else(|| err("invalid_params", "missing data"))?;
                // Refuse before decoding: base64 is 4/3 of the raw size.
                if data.len() > BULK_CHUNK_BYTES.div_ceil(3) * 4 {
                    return Err(err(
                        "too_large",
                        format!("a chunk is at most {BULK_CHUNK_BYTES} bytes"),
                    ));
                }
                let t = store
                    .open
                    .get_mut(&id)
                    .filter(|t| t.owner == owner)
                    .ok_or_else(|| err("not_found", format!("no bulk transfer {id} of yours")))?;
                if t.done {
                    return Err(err("invalid_params", "the transfer has ended"));
                }
                if seq < t.next {
                    return Err(err(
                        "duplicate_chunk",
                        format!("chunk {seq} was received; next is {}", t.next),
                    ));
                }
                if seq > t.next {
                    return Err(err(
                        "missing_chunk",
                        format!("chunk {} is missing; got {seq}", t.next),
                    ));
                }
                let raw = b64_decode(&data).map_err(|m| err("invalid_params", m))?;
                if raw.is_empty() || raw.len() > BULK_CHUNK_BYTES {
                    return Err(err(
                        "too_large",
                        format!("a chunk is 1 to {BULK_CHUNK_BYTES} bytes"),
                    ));
                }
                if t.data.len() + raw.len() > t.total {
                    store.open.remove(&id);
                    return Err(err(
                        "too_large",
                        "the chunks passed the declared total; the transfer was discarded",
                    ));
                }
                t.data.extend_from_slice(&raw);
                t.next += 1;
                t.touched = Instant::now();
                Ok(json!({"bulk": id, "next": t.next, "received": t.data.len()}))
            }
            "end" => {
                let id = need(&a.bulk)?;
                let t = store
                    .open
                    .get_mut(&id)
                    .filter(|t| t.owner == owner)
                    .ok_or_else(|| err("not_found", format!("no bulk transfer {id} of yours")))?;
                if t.data.len() != t.total {
                    return Err(err(
                        "incomplete",
                        format!("received {} of {} bytes", t.data.len(), t.total),
                    ));
                }
                t.done = true;
                t.touched = Instant::now();
                Ok(json!({"bulk": id, "bytes": t.total}))
            }
            "cancel" => {
                let id = need(&a.bulk)?;
                if store.open.get(&id).is_some_and(|t| t.owner == owner) {
                    store.open.remove(&id);
                }
                Ok(json!({"bulk": id, "cancelled": true}))
            }
            other => Err(err("invalid_params", format!("unknown bulk op {other}"))),
        }
    }
}
