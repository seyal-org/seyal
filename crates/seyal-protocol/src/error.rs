//! Stable, machine-readable errors. The code is the contract; the message is for people.

use serde::{Deserialize, Serialize};

/// An error on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Stable machine-readable code, e.g. `not_found`, `invalid_params`, `denied`.
    pub code: String,
    pub message: String,
}

impl ErrorBody {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        ErrorBody {
            code: code.into(),
            message: message.into(),
        }
    }

    /// The code as a typed value (unknown codes stay available as `Other`).
    pub fn kind(&self) -> ErrorCode {
        ErrorCode::from_code(&self.code)
    }
}

impl std::fmt::Display for ErrorBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ErrorBody {}

/// The codes the contract itself defines (transport, framing, negotiation). Actions add their own
/// codes; those arrive as `Other` so a newer service never breaks an older client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCode {
    /// The request or frame is malformed or its parameters are invalid.
    InvalidParams,
    /// The method does not exist (never a successful empty reply).
    UnknownMethod,
    /// A frame or field exceeded its named limit ([`crate::limits`]).
    TooLarge,
    /// No common protocol major version (`core.hello`).
    IncompatibleProtocol,
    /// A required feature is missing (`core.hello`).
    MissingFeature,
    /// The caller may not do this.
    Denied,
    /// A budget (connections, in-flight requests or bytes) is used up; retry later.
    Busy,
    /// A code this build does not know.
    Other(String),
}

impl ErrorCode {
    pub fn from_code(code: &str) -> ErrorCode {
        match code {
            "invalid_params" => ErrorCode::InvalidParams,
            "unknown_method" => ErrorCode::UnknownMethod,
            "too_large" => ErrorCode::TooLarge,
            "incompatible_protocol" => ErrorCode::IncompatibleProtocol,
            "missing_feature" => ErrorCode::MissingFeature,
            "denied" => ErrorCode::Denied,
            "busy" => ErrorCode::Busy,
            other => ErrorCode::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            ErrorCode::InvalidParams => "invalid_params",
            ErrorCode::UnknownMethod => "unknown_method",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::IncompatibleProtocol => "incompatible_protocol",
            ErrorCode::MissingFeature => "missing_feature",
            ErrorCode::Denied => "denied",
            ErrorCode::Busy => "busy",
            ErrorCode::Other(s) => s,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_unknown_ones_survive() {
        for c in [
            "invalid_params",
            "unknown_method",
            "too_large",
            "incompatible_protocol",
            "missing_feature",
            "denied",
            "busy",
            "something_newer",
        ] {
            assert_eq!(ErrorCode::from_code(c).as_str(), c);
        }
        assert_eq!(
            ErrorBody::new("something_newer", "x").kind(),
            ErrorCode::Other("something_newer".into())
        );
    }
}
