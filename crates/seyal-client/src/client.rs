//! The socket client.

use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
};

use serde_json::Value;
use seyal_protocol::{
    ErrorBody, Frame, FrameError, Request, Unsent,
    limits::{CONTROL_FRAME_BYTES, reply_class},
    read_frame_max, screen_request, write_frame_max,
};

use crate::{Calls, ClientError, socket};

/// How long a reply may take beyond the wait the request itself asks for (`timeout_ms`,
/// `wait_ms`). A long-poll is never cut short by this: its own wait is added.
pub const REPLY_DEADLINE: std::time::Duration = std::time::Duration::from_secs(120);

/// The longest a reply to `method` with `params` may take: [`REPLY_DEADLINE`] plus the wait the
/// request itself asks for (`timeout_ms`, `wait_ms`, clamped to the contract's `MAX_WAIT_MS`), or
/// for a waiting method with no explicit wait the whole `MAX_WAIT_MS`: a long poll, screen wait
/// or `agent.prompt {wait}` is never cut short.
pub fn reply_deadline(method: &str, params: &Value) -> std::time::Duration {
    REPLY_DEADLINE
        + std::time::Duration::from_millis(seyal_protocol::limits::wait_budget_ms(method, params))
}

pub struct Client {
    conn: UnixStream,
    path: PathBuf,
    next: u64,
    /// `None`: derive each call's deadline ([`REPLY_DEADLINE`] plus the call's own wait); `Some`:
    /// the caller's fixed read timeout from [`Client::set_reply_timeout`].
    fixed_timeout: Option<Option<std::time::Duration>>,
    /// A reply broke the contract (oversize header): the stream is out of step, so it is not used
    /// again.
    broken: bool,
    /// `core.hello` succeeded on this connection ([`Client::ensure_negotiated`]).
    agreed: bool,
    advertised_channel: Option<Value>,
    local_verified: bool,
}

impl Client {
    /// True once a reply broke the contract and the stream can no longer be used. A request refused
    /// before it was sent leaves the stream in step, so this stays false for it.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    pub fn connect(path: &Path) -> Result<Client, ClientError> {
        Ok(Client {
            conn: socket::connect_verified(path).map_err(ClientError::Connect)?,
            path: path.to_path_buf(),
            next: 0,
            fixed_timeout: None,
            broken: false,
            agreed: false,
            advertised_channel: None,
            local_verified: false,
        })
    }

    /// Opens a local app service and verifies its channel on this connection.
    pub fn connect_local(path: &Path) -> Result<Self, ClientError> {
        let mut client = Self::connect(path)?;
        client.verify_local_channel()?;
        Ok(client)
    }

    /// Before sending credentials or actions to a local service, verify the channel on the
    /// opened connection. Old services have no marker and are accepted only at a managed
    /// socket for this channel. Custom sockets require an explicit channel in the reply.
    pub fn verify_local_channel(&mut self) -> Result<(), ClientError> {
        if self.local_verified {
            return Ok(());
        }
        if !self.agreed {
            let previous = self.fixed_timeout;
            // A caller with its own reply budget (an agent hook) spends it here as it chooses;
            // everyone else waits at most a second for a service to name itself.
            let timeout = previous
                .flatten()
                .unwrap_or(std::time::Duration::from_secs(1));
            self.fixed_timeout = Some(Some(timeout));
            let info = self.call("core.info", serde_json::json!({}));
            self.fixed_timeout = previous;
            self.advertised_channel = info?.get("channel").cloned();
        }
        match &self.advertised_channel {
            Some(channel) if channel.as_str() == Some(crate::channel::DIR) => {}
            None if socket::managed_channel(&self.path) == Some(crate::channel::DIR) => {}
            Some(_) => {
                return Err(ClientError::Service(ErrorBody::new(
                    "foreign_channel",
                    format!(
                        "{} belongs to a different Seyal channel than {}",
                        self.path.display(),
                        crate::channel::APP_NAME
                    ),
                )));
            }
            None => {
                return Err(ClientError::Service(ErrorBody::new(
                    "unverified_channel",
                    format!(
                        "{} does not identify a Seyal channel; update that service or use its default channel socket",
                        self.path.display()
                    ),
                )));
            }
        }
        self.local_verified = true;
        Ok(())
    }

    /// Connects and negotiates the protocol before any other request. A service that does not
    /// agree (no common major, a missing feature, or a selection outside `hello`'s range) is an
    /// error and the connection is dropped, never used as if it had agreed.
    pub fn connect_negotiated(
        path: &Path,
        hello: &seyal_protocol::Hello,
    ) -> Result<Client, ClientError> {
        let mut client = Client::connect(path)?;
        client.ensure_negotiated(hello)?;
        Ok(client)
    }

    /// Negotiates once per connection: a no-op after the first success.
    pub fn ensure_negotiated(&mut self, hello: &seyal_protocol::Hello) -> Result<(), ClientError> {
        if !self.agreed {
            let reply = self.call("core.hello", serde_json::json!(hello))?;
            crate::validate_hello(hello, &reply)?;
            self.advertised_channel = reply.get("channel").cloned();
            self.agreed = true;
        }
        Ok(())
    }

    /// Clones the socket handle so another thread can interrupt a blocking call with shutdown.
    pub fn cancellation_socket(&self) -> std::io::Result<UnixStream> {
        self.conn.try_clone()
    }

    /// Connects to this user's daemon, found among the per-user socket candidates (STATE-021).
    pub fn connect_default() -> Result<Client, ClientError> {
        let (d, failure) = socket::discover_with_failure(&socket::candidates());
        if let Some((path, error)) = failure {
            return Err(ClientError::Connect(std::io::Error::new(
                error.kind(),
                format!("cannot use {}: {error}", path.display()),
            )));
        }
        if !d.live {
            return Err(ClientError::Connect(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no seyald is running (looked for {})", d.socket.display()),
            )));
        }
        Self::connect(&d.socket)
    }

    /// Bounds how long a reply may take (`None`: wait forever). A timeout surfaces as [`ClientError::OutcomeUnknown`].
    pub fn set_reply_timeout(&mut self, t: Option<std::time::Duration>) -> Result<(), ClientError> {
        self.fixed_timeout = Some(t);
        self.conn
            .set_read_timeout(t)
            .map_err(|e| ClientError::Link(e.to_string()))
    }

    /// [`Calls::call_checked`] without importing the trait (the surface callers have always had).
    pub fn call_checked(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, ErrorBody>, ClientError> {
        Calls::call_checked(self, method, params)
    }

    /// [`Calls::call`] without importing the trait.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        Calls::call(self, method, params)
    }

    /// Events after `after`; continue from the `seq` of the last event returned (a batch holds at most 128 events, so `last_seq` can be ahead of it). Raw form: prefer
    /// [`Calls::events_poll`] with a `Cursor`.
    pub fn poll_events(&mut self, after: u64, timeout_ms: u64) -> Result<Value, ClientError> {
        Calls::call(
            self,
            "events.poll",
            serde_json::json!({"after": after, "timeout_ms": timeout_ms}),
        )
    }
}

impl Client {
    /// The error the service queued before it closed the connection, if one is waiting. Only an
    /// unattributed (id 0) error response counts: nothing else is trusted after a failed write.
    fn pending_refusal(&mut self) -> Option<ErrorBody> {
        // Non-blocking: what the service queued before it closed is already here, and a socket
        // that is closed refuses a read timeout on some systems.
        self.conn.set_nonblocking(true).ok()?;
        let frame = read_frame_max(&mut self.conn, CONTROL_FRAME_BYTES);
        let _ = self.conn.set_nonblocking(false);
        match frame {
            Ok(Some(Frame::Response(r))) if r.id == 0 && !r.ok => r.error,
            _ => None,
        }
    }
}

impl Calls for Client {
    fn call_checked(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, ErrorBody>, ClientError> {
        if self.broken {
            return Err(ClientError::Link(
                "connection closed after a frame the contract forbids".into(),
            ));
        }
        // The sender enforces the receiver's limits: nothing over a limit is sent, and the
        // in-process adapter refuses the same requests the same way (`screen_request`).
        match screen_request(method, &params) {
            Ok(()) => {}
            Err(Unsent::TooLarge(e)) => return Err(ClientError::Frame(e)),
            Err(Unsent::Refused(e)) => return Ok(Err(e)),
        }
        let deadline = match self.fixed_timeout {
            Some(t) => t,
            None => Some(reply_deadline(method, &params)),
        };
        // macOS refuses socket options on a connection the service already closed (EINVAL): the
        // refusal it queued first is still the answer.
        if let Err(e) = self.conn.set_read_timeout(deadline) {
            return match self.pending_refusal() {
                Some(refusal) => Ok(Err(refusal)),
                None => Err(ClientError::Link(e.to_string())),
            };
        }
        self.next += 1;
        let id = self.next;
        let reply_max = reply_class(method).limit();
        let sent = write_frame_max(
            &mut self.conn,
            &Request {
                id,
                method: method.into(),
                params,
            },
            CONTROL_FRAME_BYTES,
        );
        // A service at its connection cap answers `busy` and closes at once. The reply is
        // already queued, but writing to the closed peer can fail first (Linux: EPIPE, or
        // ECONNRESET): read what the service said before reporting a bare link error.
        if let Err(e) = &sent
            && matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            )
            && let Some(refusal) = self.pending_refusal()
        {
            return Ok(Err(refusal));
        }
        sent.map_err(
            |e| match e.get_ref().and_then(|i| i.downcast_ref::<FrameError>()) {
                // Keep the real size and limit of a request that was refused before sending.
                Some(FrameError::TooLarge { len, max }) => {
                    ClientError::Frame(FrameError::TooLarge {
                        len: *len,
                        max: *max,
                    })
                }
                // The frame was not fully sent, and a service never runs an incomplete frame: a
                // definite failure (a fresh connection may be retried). Only a failure after the
                // whole request was sent leaves the outcome unknown (below).
                _ => ClientError::Link(e.to_string()),
            },
        )?;
        loop {
            match read_frame_max(&mut self.conn, reply_max) {
                Ok(None) => {
                    return Err(ClientError::OutcomeUnknown(
                        "daemon closed the connection before replying".into(),
                    ));
                }
                Ok(Some(Frame::Response(r))) if r.id == id => {
                    return Ok(r.into_result()?);
                }
                Ok(Some(Frame::Response(r))) if r.id == 0 && !r.ok => {
                    // The service rejected a frame it could not attribute to a request.
                    return Ok(Err(r.error.unwrap_or_else(|| {
                        ErrorBody::new("invalid_params", "service rejected a frame")
                    })));
                }
                Ok(Some(_)) => {}
                // The request was sent: a failed or timed-out read says nothing about its effect.
                Err(FrameError::Io(e)) => return Err(ClientError::OutcomeUnknown(e.to_string())),
                Err(FrameError::Truncated) => {
                    self.broken = true;
                    return Err(ClientError::OutcomeUnknown(
                        "the reply ended inside a frame".into(),
                    ));
                }
                Err(e) => {
                    // Whatever the violation, the rest of the stream cannot be trusted to align.
                    self.broken = true;
                    return Err(ClientError::Frame(e));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn a_reply_may_take_its_own_wait_plus_the_deadline_never_less() {
        let long = Duration::from_millis(seyal_protocol::limits::MAX_WAIT_MS);
        assert_eq!(reply_deadline("core.info", &json!({})), REPLY_DEADLINE);
        assert_eq!(
            reply_deadline("session.wait", &json!({"timeout_ms": 5000})),
            REPLY_DEADLINE + Duration::from_secs(5)
        );
        assert_eq!(
            reply_deadline("screen.sync", &json!({"wait_ms": 30000, "timeout_ms": 10})),
            REPLY_DEADLINE + Duration::from_secs(30)
        );
        // The service honours waits up to its own cap (10 minutes): so does the client.
        assert_eq!(
            reply_deadline("job.wait", &json!({"timeout_ms": 600_000})),
            REPLY_DEADLINE + long
        );
        assert_eq!(
            reply_deadline("job.wait", &json!({"timeout_ms": u64::MAX})),
            REPLY_DEADLINE + long
        );
        // A waiting method with a default wait and no timeout_ms gets the whole allowance.
        for m in ["agent.prompt", "agent.wait", "request.wait", "job.wait"] {
            assert_eq!(reply_deadline(m, &json!({})), REPLY_DEADLINE + long, "{m}");
        }
    }
}
