//! Typed client errors.

use seyal_protocol::{CursorError, ErrorBody, ErrorCode, FrameError, NegotiationError};

/// Why a call did not produce a result.
#[derive(Debug)]
pub enum ClientError {
    /// No connection could be made.
    Connect(std::io::Error),
    /// The connection failed or was closed (by the service, or after a failed negotiation).
    Link(String),
    /// The request was sent whole and may have run, but no reply arrived (the link broke after
    /// it was sent, or the reply timed out or ended inside a frame). A request that could not be
    /// fully sent is [`ClientError::Link`] instead. Unlike a
    /// definite failure, the effect may exist: do not send it again unless the action is safe or
    /// repeatable (its policy `idempotency`), or first check what state it left.
    OutcomeUnknown(String),
    /// The service sent a frame the contract forbids (malformed, truncated, oversized).
    Frame(FrameError),
    /// A reply that parsed but does not have the shape asked for.
    Malformed(String),
    /// The service answered with an error; its code is stable ([`ClientError::kind`]).
    Service(ErrorBody),
    /// Version negotiation failed: this connection must not be used as if it had agreed.
    Negotiation(NegotiationError),
    /// An events result was refused (it would have rewound or corrupted the cursor).
    Cursor(CursorError),
}

impl ClientError {
    /// The contract's code for a [`ClientError::Service`] or [`ClientError::Negotiation`] error.
    pub fn kind(&self) -> Option<ErrorCode> {
        match self {
            ClientError::Service(e) => Some(e.kind()),
            ClientError::Negotiation(e) => Some(e.code.clone()),
            _ => None,
        }
    }

    /// True when the connection cannot be reused (a fresh one may work).
    pub fn is_link(&self) -> bool {
        matches!(
            self,
            ClientError::Connect(_)
                | ClientError::Link(_)
                | ClientError::Frame(_)
                | ClientError::OutcomeUnknown(_)
        )
    }

    /// True when the request may have been executed although no reply arrived. A caller must
    /// not blindly repeat a non-idempotent action after this.
    pub fn outcome_unknown(&self) -> bool {
        matches!(self, ClientError::OutcomeUnknown(_))
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Connect(e) => write!(f, "{e}"),
            ClientError::Link(m) => f.write_str(m),
            ClientError::OutcomeUnknown(m) => {
                write!(f, "outcome unknown (the request may have run): {m}")
            }
            ClientError::Frame(e) => write!(f, "{e}"),
            ClientError::Malformed(m) => f.write_str(m),
            // `code: message`, as the untyped client reported it.
            ClientError::Service(e) => write!(f, "{e}"),
            ClientError::Negotiation(e) => write!(f, "{e}"),
            ClientError::Cursor(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<NegotiationError> for ClientError {
    fn from(e: NegotiationError) -> Self {
        ClientError::Negotiation(e)
    }
}

impl From<CursorError> for ClientError {
    fn from(e: CursorError) -> Self {
        ClientError::Cursor(e)
    }
}

impl From<FrameError> for ClientError {
    fn from(e: FrameError) -> Self {
        ClientError::Frame(e)
    }
}
