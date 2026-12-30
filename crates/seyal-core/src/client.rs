//! The client lives in the `seyal-client` crate; re-exported so the service keeps one path.

use std::path::{Path, PathBuf};

pub use seyal_client::{Calls, Client, ClientError, EventSubscription, Info};

/// What every Seyal command-line and adapter binary speaks: the current major, no required features.
pub fn tool_hello() -> seyal_protocol::Hello {
    seyal_protocol::Hello::new(1, seyal_protocol::version::VERSION)
}

/// Connects and negotiates (`core.hello`) once, before any other request. A service that shares no
/// major with this binary (or lacks a required feature) is an error and the connection is dropped.
/// A service too old to know `core.hello` is the implicit current major and is used as before.
pub fn connect_negotiated(path: &Path) -> Result<Client, ClientError> {
    let mut client = negotiate(Client::connect(path)?)?;
    client.verify_local_channel()?;
    Ok(client)
}

fn negotiate(mut client: Client) -> Result<Client, ClientError> {
    match client.ensure_negotiated(&tool_hello()) {
        Ok(()) => Ok(client),
        Err(ClientError::Service(e)) if e.code == "unknown_method" => Ok(client),
        Err(e) => Err(e),
    }
}

/// The endpoint for a local CLI or MCP tool. A pane hint is exclusive: its token is never sent
/// to the default socket when its own service cannot be reached.
#[derive(Clone)]
pub(crate) struct ToolEndpoint {
    refusal: Option<&'static str>,
    explicit: Option<PathBuf>,
    pane: Option<PathBuf>,
}

impl ToolEndpoint {
    pub(crate) fn discover() -> Self {
        Self {
            refusal: seyal_client::channel::foreign_pane_refusal(),
            explicit: std::env::var_os("SEYAL_SOCKET").map(PathBuf::from),
            pane: (!seyal_client::channel::in_foreign_pane())
                .then(|| {
                    std::env::var_os(crate::pane_route::ENV).map(crate::pane_route::descriptor_path)
                })
                .flatten(),
        }
    }

    pub(crate) fn can_start_default(&self) -> bool {
        self.refusal.is_none() && self.explicit.is_none() && self.pane.is_none()
    }

    pub(crate) fn display(&self) -> String {
        if let Some(pane) = &self.pane {
            return crate::pane_route::Route::read(pane).map_or_else(
                |_| "this pane's Seyal service".into(),
                |route| route.socket().display().to_string(),
            );
        }
        self.explicit.as_deref().map_or_else(
            || seyal_client::socket::default_socket().display().to_string(),
            |path| path.display().to_string(),
        )
    }

    fn connect_raw(&self) -> Result<Client, ClientError> {
        if let Some(message) = self.refusal {
            return Err(ClientError::Connect(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                message,
            )));
        }
        if let Some(descriptor) = &self.pane {
            let route = crate::pane_route::Route::read(descriptor).map_err(ClientError::Connect)?;
            if let Some(explicit) = &self.explicit
                && explicit.canonicalize().ok().as_deref() != Some(route.socket().as_path())
            {
                return Err(ClientError::Connect(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "SEYAL_SOCKET points to a different service than this pane; refusing to send the pane credential",
                )));
            }
            return route.connect();
        }
        if let Some(path) = self.explicit.as_deref() {
            return Client::connect(path);
        }
        Client::connect_default()
    }

    pub(crate) fn connect_with_timeout(
        &self,
        timeout: Option<std::time::Duration>,
    ) -> Result<Client, ClientError> {
        let mut client = self.connect_raw()?;
        if timeout.is_some() {
            client.set_reply_timeout(timeout)?;
        }
        client.verify_local_channel()?;
        Ok(client)
    }

    pub(crate) fn connect_negotiated(&self) -> Result<Client, ClientError> {
        let mut client = negotiate(self.connect_raw()?)?;
        client.verify_local_channel()?;
        Ok(client)
    }
}

/// A new pane route identifies the foreign channel before any connection is made. Preserve the
/// historical authentication check for an older pane that did not receive a route.
pub(crate) fn pane_token() -> Option<String> {
    if std::env::var_os(crate::pane_route::ENV).is_some()
        && seyal_client::channel::in_foreign_pane()
    {
        return None;
    }
    std::env::var("SEYAL_PANE_TOKEN").ok()
}

/// The plain refusal for an incompatible service, naming which side to upgrade; `None` for any
/// other error. `tool` is the binary's name.
pub fn incompatible_message(tool: &str, error: &ClientError) -> Option<String> {
    let (code, message) = match error {
        ClientError::Negotiation(e) => (e.code.as_str().to_string(), e.message.clone()),
        ClientError::Service(e)
            if matches!(
                e.code.as_str(),
                "incompatible_protocol"
                    | "missing_feature"
                    | "foreign_channel"
                    | "unverified_channel"
            ) =>
        {
            (e.code.clone(), e.message.clone())
        }
        _ => return None,
    };
    Some(format!(
        "{code}: {tool} cannot use the running Seyal service: {message}"
    ))
}
