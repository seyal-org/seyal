//! The client lives in the `seyal-client` crate; re-exported so the service keeps one path.

pub use seyal_client::{Calls, Client, ClientError, EventSubscription, Info};

/// What every Seyal command-line and adapter binary speaks: the current major, no required features.
pub fn tool_hello() -> seyal_protocol::Hello {
    seyal_protocol::Hello::new(1, seyal_protocol::version::VERSION)
}

/// Connects and negotiates (`core.hello`) once, before any other request. A service that shares no
/// major with this binary (or lacks a required feature) is an error and the connection is dropped.
/// A service too old to know `core.hello` is the implicit current major and is used as before.
pub fn connect_negotiated(path: &std::path::Path) -> Result<Client, ClientError> {
    let mut client = Client::connect(path)?;
    match client.ensure_negotiated(&tool_hello()) {
        Ok(()) => Ok(client),
        Err(ClientError::Service(e)) if e.code == "unknown_method" => Ok(client),
        Err(e) => Err(e),
    }
}

/// The plain refusal for an incompatible service, naming which side to upgrade; `None` for any
/// other error. `tool` is the binary's name.
pub fn incompatible_message(tool: &str, error: &ClientError) -> Option<String> {
    let (code, message) = match error {
        ClientError::Negotiation(e) => (e.code.as_str().to_string(), e.message.clone()),
        ClientError::Service(e)
            if matches!(e.code.as_str(), "incompatible_protocol" | "missing_feature") =>
        {
            (e.code.clone(), e.message.clone())
        }
        _ => return None,
    };
    Some(format!(
        "{code}: {tool} cannot use the running Seyal service: {message}"
    ))
}
