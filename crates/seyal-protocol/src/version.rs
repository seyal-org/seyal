//! Version negotiation. The **service owns selection**: a client states the range of major
//! versions it speaks (and features it requires) in `core.hello`; the service picks the highest
//! major both speak, or fails with `incompatible_protocol` / `missing_feature`. The client then
//! checks the answer against its own range ([`HelloReply::selected_for`]) and must not send other
//! requests on a connection whose negotiation failed. A connection that never says hello is
//! implicitly the current major.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ErrorBody, ErrorCode};

/// The current protocol major version.
pub const VERSION: u32 = 1;

/// What one side speaks: its supported major range and optional features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub min: u32,
    pub max: u32,
    pub features: &'static [&'static str],
}

/// A client's `core.hello` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Highest major the client speaks.
    pub protocol: u32,
    /// Lowest major the client speaks.
    #[serde(default = "one")]
    pub min_protocol: u32,
    /// Features the client cannot work without.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require: Vec<String>,
}

fn one() -> u32 {
    1
}

impl Hello {
    /// A client that speaks `min..=max`.
    pub fn new(min: u32, max: u32) -> Hello {
        Hello {
            protocol: max,
            min_protocol: min,
            require: vec![],
        }
    }

    /// Parses `core.hello` parameters, rejecting a missing or ill-typed field instead of
    /// substituting a default (unknown extra fields are ignored: `core.hello` is the one request whose params are additive).
    pub fn from_params(params: &Value) -> Result<Hello, ErrorBody> {
        serde_json::from_value(params.clone())
            .map_err(|e| ErrorBody::new("invalid_params", format!("core.hello: {e}")))
    }
}

/// Why negotiation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NegotiationError {
    pub code: ErrorCode,
    pub message: String,
}

impl From<NegotiationError> for ErrorBody {
    fn from(e: NegotiationError) -> ErrorBody {
        ErrorBody::new(e.code.as_str(), e.message)
    }
}

impl std::fmt::Display for NegotiationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for NegotiationError {}

/// Picks the major both sides speak (the highest), or says exactly why not.
pub fn negotiate(local: &Offer, hello: &Hello) -> Result<u32, NegotiationError> {
    if hello.min_protocol > hello.protocol {
        return Err(NegotiationError {
            code: ErrorCode::InvalidParams,
            message: format!(
                "min_protocol {} exceeds protocol {}",
                hello.min_protocol, hello.protocol
            ),
        });
    }
    let lo = hello.min_protocol.max(local.min);
    let hi = hello.protocol.min(local.max);
    if lo > hi {
        let advice = if hello.min_protocol > local.max {
            "upgrade seyald on this machine"
        } else {
            "upgrade the client (this seyald no longer speaks it)"
        };
        return Err(NegotiationError {
            code: ErrorCode::IncompatibleProtocol,
            message: format!(
                "client speaks {}..={}, seyald speaks {}..={}; {advice}",
                hello.min_protocol, hello.protocol, local.min, local.max
            ),
        });
    }
    if let Some(f) = hello
        .require
        .iter()
        .find(|f| !local.features.contains(&f.as_str()))
    {
        return Err(NegotiationError {
            code: ErrorCode::MissingFeature,
            message: format!(
                "seyald lacks required feature {f}; upgrade seyald (has: {:?})",
                local.features
            ),
        });
    }
    Ok(hi)
}

/// The `core.hello` result. Unknown fields are ignored so a newer service stays readable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloReply {
    /// The major the service selected.
    pub negotiated: u32,
    #[serde(default)]
    pub protocol: u32,
    #[serde(default)]
    pub min_protocol: u32,
    #[serde(default)]
    pub features: Vec<String>,
}

impl HelloReply {
    pub fn from_result(result: &Value) -> Result<HelloReply, ErrorBody> {
        serde_json::from_value(result.clone()).map_err(|e| {
            ErrorBody::new("invalid_params", format!("malformed core.hello reply: {e}"))
        })
    }

    /// The selected major, if it is one this client speaks (`min..=max`). A service that selects
    /// outside the client's range has not negotiated anything.
    pub fn selected_for(&self, min: u32, max: u32) -> Result<u32, NegotiationError> {
        if (min..=max).contains(&self.negotiated) {
            Ok(self.negotiated)
        } else {
            Err(NegotiationError {
                code: ErrorCode::IncompatibleProtocol,
                message: format!(
                    "service selected protocol {}, client speaks {min}..={max}",
                    self.negotiated
                ),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: Offer = Offer {
        min: 1,
        max: 3,
        features: &["a", "b"],
    };

    #[test]
    fn highest_common_major_wins() {
        assert_eq!(negotiate(&LOCAL, &Hello::new(1, 9)), Ok(3));
        assert_eq!(negotiate(&LOCAL, &Hello::new(1, 2)), Ok(2));
        assert_eq!(negotiate(&LOCAL, &Hello::new(3, 5)), Ok(3));
    }

    #[test]
    fn unsupported_major_fails_both_ways() {
        let new_client = negotiate(&LOCAL, &Hello::new(4, 6)).unwrap_err();
        assert_eq!(new_client.code, ErrorCode::IncompatibleProtocol);
        assert!(new_client.message.contains("upgrade seyald"));
        let mut offer = LOCAL;
        offer.min = 2;
        let old_client = negotiate(&offer, &Hello::new(1, 1)).unwrap_err();
        assert_eq!(old_client.code, ErrorCode::IncompatibleProtocol);
        assert!(old_client.message.contains("upgrade the client"));
    }

    #[test]
    fn inverted_range_and_missing_feature_are_distinct_errors() {
        assert_eq!(
            negotiate(&LOCAL, &Hello::new(2, 1)).unwrap_err().code,
            ErrorCode::InvalidParams
        );
        let mut h = Hello::new(1, 1);
        h.require = vec!["a".into(), "teleport".into()];
        assert_eq!(
            negotiate(&LOCAL, &h).unwrap_err().code,
            ErrorCode::MissingFeature
        );
    }

    #[test]
    fn params_are_validated_and_extras_ignored() {
        let h =
            Hello::from_params(&serde_json::json!({"protocol": 2, "future_field": [1]})).unwrap();
        assert_eq!((h.protocol, h.min_protocol), (2, 1));
        for bad in [
            serde_json::json!({}),
            serde_json::json!({"protocol": "2"}),
            serde_json::json!({"protocol": 1, "min_protocol": -1}),
            serde_json::json!({"protocol": 4294967296u64}),
            serde_json::json!({"protocol": 1, "require": "tape"}),
            serde_json::json!(null),
        ] {
            assert_eq!(
                Hello::from_params(&bad).unwrap_err().code,
                "invalid_params",
                "{bad}"
            );
        }
    }

    #[test]
    fn a_reply_outside_the_client_range_is_not_a_negotiation() {
        let r =
            HelloReply::from_result(&serde_json::json!({"negotiated": 2, "extra": true})).unwrap();
        assert_eq!(r.selected_for(1, 2), Ok(2));
        assert_eq!(
            r.selected_for(3, 4).unwrap_err().code,
            ErrorCode::IncompatibleProtocol
        );
        assert!(HelloReply::from_result(&serde_json::json!({"protocol": 1})).is_err());
    }
}
