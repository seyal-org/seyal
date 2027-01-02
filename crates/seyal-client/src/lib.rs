//! Typed client of the Seyal service. Depends on `seyal-protocol` only: never on the runtime.
//!
//! One surface, two boundaries: [`Calls`] is the typed API (`info`, `hello`, `events_poll`,
//! `call_typed`, plus the raw escape hatch `call_checked` for actions this build has no type for).
//! [`Client`] implements it over the Unix socket; `seyal-core` implements it for its embedded
//! adapter, so a caller cannot tell the boundaries apart except by [`ClientError::Link`].
//!
//! Errors are typed ([`ClientError`]): a service error keeps its stable code
//! ([`ClientError::kind`]); a broken link, a malformed reply and a failed negotiation are distinct.

#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod bulk;
pub mod channel;
mod client;
mod error;
mod subscription;

pub mod lru;
pub mod screen_client;
pub mod socket;
pub mod sync;
pub mod zone;

pub use client::{Client, REPLY_DEADLINE, reply_deadline};
pub use error::ClientError;
pub use subscription::{Batch, EventSubscription};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use seyal_protocol::{
    Cursor, ErrorBody, ErrorCode, EventPoll, Hello, HelloReply, NegotiationError,
};

/// What `core.info` reports. Unknown fields are ignored, so a newer service stays readable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    #[serde(default)]
    pub min_protocol: u32,
    #[serde(default)]
    pub features: Vec<String>,
}

/// Items per page when [`Calls::call_listing`] walks a listing, and the most it returns.
const LISTING_PAGE: usize = 500;
pub const MAX_LISTING_ITEMS: usize = 100_000;
const MAX_LISTING_BYTES: usize = 64 * 1024 * 1024;
const AUTO_PAGED_LISTINGS: &[&str] = &[
    "work.list",
    "task.list",
    "receipt.list",
    "artifact.list",
    "attachment.list",
    "inbox.list",
    "request.list",
    "agent.list",
    "checkpoint.list",
    "plugin.list",
];

/// The service API as typed calls. Implemented by the socket [`Client`] and by the embedded
/// adapter; every provided method goes through [`Calls::call_checked`], so both boundaries obey
/// the same contract.
pub trait Calls {
    /// Sends one request. The outer error means the link or the reply is unusable; the inner one
    /// is the service's own typed error. This is also the escape hatch for actions (or fields)
    /// newer than this build: params and result are plain JSON.
    fn call_checked(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, ErrorBody>, ClientError>;

    /// Like [`Calls::call_checked`], with a service error as [`ClientError::Service`].
    fn call(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        self.call_checked(method, params)?
            .map_err(ClientError::Service)
    }

    /// A call with typed parameters and a typed result. A result that does not fit `R` is
    /// [`ClientError::Malformed`], never a default.
    fn call_typed<P: Serialize, R: DeserializeOwned>(
        &mut self,
        method: &str,
        params: &P,
    ) -> Result<R, ClientError>
    where
        Self: Sized,
    {
        let params =
            serde_json::to_value(params).map_err(|e| ClientError::Malformed(e.to_string()))?;
        let v = self.call(method, params)?;
        serde_json::from_value(v).map_err(|e| ClientError::Malformed(format!("{method}: {e}")))
    }

    /// A listing action, whole. Called without `offset`/`limit`, a listing that is too large for
    /// one reply (`too_large`) is fetched page by page (the listing actions answer
    /// `{items, total, offset, more, next}` once either is given) and returned in the unpaged
    /// shape, up to [`MAX_LISTING_ITEMS`] items and 64 MiB of serialized item data. Object metadata
    /// such as inbox counts and hosts is preserved. An action that does not page keeps its
    /// `too_large`, with a hint. A call that already pages is passed through.
    fn call_listing(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        let pages = |p: &Value| p.get("offset").is_some() || p.get("limit").is_some();
        if pages(&params) || !AUTO_PAGED_LISTINGS.contains(&method) {
            return self.call(method, params);
        }
        let first = self.call(method, params.clone());
        let Err(ClientError::Service(too_large)) = &first else {
            return first;
        };
        if too_large.code != "too_large" || pages(&params) {
            return first;
        }
        let hint = |mut e: ErrorBody, more: &str| {
            e.message = format!("{}; {more}", e.message);
            ClientError::Service(e)
        };
        let mut items: Vec<Value> = vec![];
        let mut bytes = 0usize;
        let mut total = None;
        let mut metadata = None;
        loop {
            let offset = items.len();
            let mut p = params.clone();
            match p.as_object_mut() {
                Some(o) => {
                    o.insert("offset".into(), json!(offset));
                    o.insert("limit".into(), json!(LISTING_PAGE));
                }
                None => p = json!({"offset": items.len(), "limit": LISTING_PAGE}),
            }
            let page = match self.call(method, p) {
                Ok(v) => v,
                Err(ClientError::Service(e)) if e.code == "invalid_params" => {
                    return Err(hint(
                        too_large.clone(),
                        "this action does not page; narrow it with its own filters",
                    ));
                }
                Err(e) => return Err(e),
            };
            let (Some(got), Some(more), Some(page_offset), Some(page_total), Some(next)) = (
                page["items"].as_array(),
                page["more"].as_bool(),
                page["offset"].as_u64(),
                page["total"].as_u64(),
                page["next"].as_u64(),
            ) else {
                return Err(hint(
                    too_large.clone(),
                    "the paged reply is missing valid continuation metadata",
                ));
            };
            let expected_next = offset.saturating_add(got.len());
            if page_offset != offset as u64
                || page_total < page_offset
                || next != expected_next as u64
                || got.len() > LISTING_PAGE
                || (more && next <= page_offset)
                || total.is_some_and(|t| t != page_total)
            {
                return Err(hint(
                    too_large.clone(),
                    "the paged reply did not make consistent forward progress",
                ));
            }
            total = Some(page_total);
            if metadata.is_none() {
                let mut first = page.clone();
                if let Some(object) = first.as_object_mut() {
                    for key in ["items", "total", "offset", "more", "next"] {
                        object.remove(key);
                    }
                }
                metadata = Some(first);
            }
            for item in got {
                bytes =
                    bytes.saturating_add(serde_json::to_vec(item).map_or(usize::MAX, |v| v.len()));
                if bytes > MAX_LISTING_BYTES {
                    return Err(hint(
                        too_large.clone(),
                        &format!(
                            "more than {MAX_LISTING_BYTES} bytes; page it yourself with limit and offset"
                        ),
                    ));
                }
                items.push(item.clone());
            }
            if items.len() > MAX_LISTING_ITEMS {
                return Err(hint(
                    too_large.clone(),
                    &format!(
                        "more than {MAX_LISTING_ITEMS} items; page it yourself with limit and offset"
                    ),
                ));
            }
            if !more {
                if next != page_total || items.len() as u64 != page_total {
                    return Err(hint(
                        too_large.clone(),
                        "the final page did not match the reported item count",
                    ));
                }
                let mut result = metadata.take().unwrap_or(Value::Null);
                if let Some(object) = result.as_object_mut() {
                    if object.is_empty() {
                        return Ok(Value::Array(items));
                    }
                    object.insert("items".into(), Value::Array(items));
                } else {
                    return Err(hint(
                        too_large.clone(),
                        "the paged reply has an invalid shape",
                    ));
                }
                return Ok(result);
            }
        }
    }

    fn info(&mut self) -> Result<Info, ClientError>
    where
        Self: Sized,
    {
        self.call_typed("core.info", &json!({}))
    }

    /// Negotiates the protocol major with the service. The service selects; this checks that the
    /// selection is within `hello`'s range, so a service that answers outside it has not agreed.
    fn hello(&mut self, hello: &Hello) -> Result<u32, ClientError>
    where
        Self: Sized,
    {
        let reply: Value = self.call("core.hello", json!(hello))?;
        validate_hello(hello, &reply)
    }

    /// Polls events from the cursor's acknowledged position, in either wire form (the embedded
    /// call returns the bare list, the daemon an object); the answer is always an [`EventPoll`].
    fn events_poll(
        &mut self,
        cursor: &Cursor,
        timeout_ms: u64,
        limit: Option<usize>,
    ) -> Result<EventPoll, ClientError> {
        let v = self.call("events.poll", cursor.resume_params(timeout_ms, limit))?;
        Ok(EventPoll::from_wire(&v, cursor.last)?)
    }
}

fn validate_hello(hello: &Hello, reply: &Value) -> Result<u32, ClientError> {
    let reply = HelloReply::from_result(reply).map_err(|e| ClientError::Malformed(e.message))?;
    // A service that does not list a feature the client requires has not agreed to it.
    if let Some(f) = hello.require.iter().find(|f| !reply.features.contains(f)) {
        return Err(NegotiationError {
            code: ErrorCode::MissingFeature,
            message: format!("service did not confirm required feature {f}"),
        }
        .into());
    }
    Ok(reply.selected_for(hello.min_protocol, hello.protocol)?)
}

#[cfg(test)]
mod listing_tests {
    use super::*;

    struct TooLarge {
        calls: usize,
    }

    impl Calls for TooLarge {
        fn call_checked(
            &mut self,
            _method: &str,
            _params: Value,
        ) -> Result<Result<Value, ErrorBody>, ClientError> {
            self.calls += 1;
            Ok(Err(ErrorBody::new(
                "too_large",
                "fixture response is too large",
            )))
        }
    }

    #[test]
    fn a_mutating_action_that_answers_too_large_is_never_replayed() {
        let mut calls = TooLarge { calls: 0 };
        let error = calls
            .call_listing("task.create", json!({"title": "fixture"}))
            .unwrap_err();
        assert!(matches!(error, ClientError::Service(e) if e.code == "too_large"));
        assert_eq!(calls.calls, 1);
    }

    #[test]
    fn an_explicit_listing_page_is_sent_once() {
        let mut calls = TooLarge { calls: 0 };
        let error = calls
            .call_listing("task.list", json!({"limit": 5}))
            .unwrap_err();
        assert!(matches!(error, ClientError::Service(e) if e.code == "too_large"));
        assert_eq!(calls.calls, 1);
    }
}
