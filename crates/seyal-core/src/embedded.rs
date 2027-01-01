//! The embedded adapter as a typed client: the same `seyal_client::Calls` surface as the socket
//! client, over `Runtime::call` in process. There is no link, so it never returns a link error.
//! A request passes the checks the socket client applies before sending
//! (`seyal_protocol::screen_request`: the control frame, the nesting limit, then one input message), and a reply to the same size class as on the socket
//! (`limits::reply_class`), so a call refused over the socket is refused here too, with the same
//! code: the adapter accepts no payload the daemon rejects.

use std::{io, sync::Arc};

use serde::Serialize;
use serde_json::Value;
use seyal_client::{Calls, ClientError};
use seyal_protocol::{ErrorBody, Unsent, limits::reply_class, screen_request};

use crate::runtime::Runtime;

pub struct Embedded(pub Arc<Runtime>);

/// The shape of a successful reply frame, borrowed (only its size is wanted).
#[derive(Serialize)]
struct Envelope<'a> {
    id: u64,
    ok: bool,
    result: &'a Value,
}

/// Counts bytes written and keeps none.
struct Count(usize);

impl io::Write for Count {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0 += b.len();
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `Err(too_large)` when `result` would not fit `method`'s reply class on the socket.
pub(crate) fn check_reply_size(method: &str, result: &Value) -> Result<(), ErrorBody> {
    let limit = reply_class(method).limit();
    let mut n = Count(0);
    let _ = serde_json::to_writer(
        &mut n,
        &Envelope {
            id: u64::from(u32::MAX),
            ok: true,
            result,
        },
    );
    if n.0 > limit {
        return Err(ErrorBody {
            code: "too_large".into(),
            message: format!("the reply to {method} exceeds the {limit} byte frame limit"),
        });
    }
    Ok(())
}

/// An oversized user-input message refused here, before `Runtime::call`, is counted as
/// `Runtime::call` counts it, so `core.health` reports every one. Only the input refusal counts:
/// a frame or nesting refusal is what the daemon counts as a frame refusal, and it does not reach
/// the input counter.
fn count_refused_input(checked: &Result<(), Unsent>) {
    if matches!(checked, Err(Unsent::Refused(e)) if e.code == "too_large") {
        crate::limits::global()
            .inputs_too_large
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Runtime {
    /// `call` at the embedded boundary: the request held to what a socket peer can deliver, the
    /// reply to the same size class as on the socket. What is refused over the socket is refused
    /// here (the in-process adapter and `seyal-term --local`), before anything runs.
    pub fn call_within_class(
        self: &Arc<Self>,
        method: &str,
        params: Value,
    ) -> Result<Value, ErrorBody> {
        let checked = screen_request(method, &params);
        count_refused_input(&checked);
        match checked {
            Ok(()) => self.call_reply_within_class(method, params),
            Err(Unsent::TooLarge(e)) => Err(e.refusal()),
            Err(Unsent::Refused(e)) => Err(e),
        }
    }

    /// `call` with the reply held to its class; the request was already checked.
    fn call_reply_within_class(
        self: &Arc<Self>,
        method: &str,
        params: Value,
    ) -> Result<Value, ErrorBody> {
        let v = self.as_local_edit_client(|| self.call(method, params))?;
        check_reply_size(method, &v)?;
        Ok(v)
    }
}

impl Calls for Embedded {
    fn call_checked(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, ErrorBody>, ClientError> {
        // Exactly what the socket client does before sending (nothing is sent there).
        let checked = screen_request(method, &params);
        count_refused_input(&checked);
        match checked {
            Ok(()) => Ok(self.0.call_reply_within_class(method, params)),
            Err(Unsent::TooLarge(e)) => Err(ClientError::Frame(e)),
            Err(Unsent::Refused(e)) => Ok(Err(e)),
        }
    }
}
