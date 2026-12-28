//! Bounded Agent Client Protocol v1 driver. This module owns the protocol and child process;
//! Core callers own run identity, persistence, permission decisions, and event projection.
//!
//! Wire contract: official ACP schema v1.39.1, pinned at
//! `agentclientprotocol/agent-client-protocol@ab8f3f9691c6f31a79acd98ac5163244b5553f7b`.

pub(crate) mod managed;
mod permissions;
mod takeover_support;

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) const SCHEMA_VERSION: &str = "1.39.1";
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const MESSAGE_QUEUE: usize = 64;
const CONTROL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
#[cfg(not(test))]
const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(test)]
const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(100);
const MAX_TURN_MESSAGES: usize = 16_384;
const MAX_TURN_BYTES: usize = 64 * 1024 * 1024;
const STDERR_LIMIT: usize = 4096;

/// ACP command from a validated profile. Arguments are literal argv entries, never shell text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeover: Option<Vec<String>>,
    #[serde(default)]
    pub meta: HashMap<String, Value>,
    #[serde(default)]
    pub permissions: Vec<super::manifest::Perm>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileValidationError {
    Command,
    Takeover,
    Permissions,
    Meta,
}
impl std::fmt::Display for ProfileValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Command => "command is empty or outside its limits",
            Self::Takeover => {
                "takeover must include exactly one {session} and stay within argv limits"
            }
            Self::Permissions => "permissions exceed 64 entries",
            Self::Meta => "meta exceeds 64 entries or 16 KiB",
        })
    }
}

impl Profile {
    pub(crate) fn validate(&self) -> Result<(), ProfileValidationError> {
        validate_argv(&self.command, false).map_err(|_| ProfileValidationError::Command)?;
        if let Some(argv) = &self.takeover {
            validate_argv(argv, true).map_err(|_| ProfileValidationError::Takeover)?;
            let count = argv
                .iter()
                .map(|s| s.matches("{session}").count())
                .sum::<usize>();
            if count != 1
                || argv.first().is_some_and(|s| s.contains("{session}"))
                || !argv.iter().any(|s| s == "{session}")
            {
                return Err(ProfileValidationError::Takeover);
            }
        }
        if self.permissions.len() > 64 {
            return Err(ProfileValidationError::Permissions);
        }
        if self.meta.len() > 64
            || serde_json::to_vec(&self.meta).map_or(true, |v| v.len() > 16 * 1024)
        {
            return Err(ProfileValidationError::Meta);
        }
        Ok(())
    }
}

fn validate_argv(argv: &[String], session: bool) -> Result<(), ProfileValidationError> {
    if argv.is_empty() || argv.len() > 128 {
        return Err(if session {
            ProfileValidationError::Takeover
        } else {
            ProfileValidationError::Command
        });
    }
    let mut total = 0usize;
    for arg in argv {
        total = total.saturating_add(arg.len());
        if arg.is_empty()
            || arg.len() > 4096
            || arg.contains('\0')
            || (!session && arg.contains("{session}"))
        {
            return Err(if session {
                ProfileValidationError::Takeover
            } else {
                ProfileValidationError::Command
            });
        }
    }
    if total > 16 * 1024 {
        return Err(if session {
            ProfileValidationError::Takeover
        } else {
            ProfileValidationError::Command
        });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub run_id: String,
    pub connection_id: String,
    /// Opaque Core correlation session (`acp-<hex>`).
    pub session: String,
    /// Agent-provided ACP session id, never exposed as the Core session identity.
    pub provider_session: String,
    pub generation: u64,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PermissionRequest {
    pub binding: Binding,
    pub request_id: Value,
    pub tool_call: Value,
    pub options: Vec<PermissionOption>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PermissionDecision {
    pub binding: Binding,
    pub request_id: Value,
    pub option_id: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PermissionError {
    RunEnded,
    CoreUnavailable,
}
impl PermissionRequest {
    /// Returns the option only for a matching run, connection, session, turn and request id.
    pub(crate) fn accepted_option<'a>(&self, decision: &'a PermissionDecision) -> Option<&'a str> {
        if self.binding != decision.binding || self.request_id != decision.request_id {
            return None;
        }
        let id = decision.option_id.as_deref()?;
        self.options.iter().any(|o| o.option_id == id).then_some(id)
    }
    pub(crate) fn decision(&self, option_id: Option<String>) -> PermissionDecision {
        PermissionDecision {
            binding: self.binding.clone(),
            request_id: self.request_id.clone(),
            option_id,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    Update { binding: Binding, update: Value },
    PermissionRequest(PermissionRequest),
    UnknownUpdate { binding: Binding, kind: String },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TurnResult {
    pub stop_reason: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Capabilities {
    pub load_session: bool,
    pub resume: bool,
    pub close: bool,
}

#[derive(Debug)]
pub(crate) enum Error {
    Io(String),
    Protocol(String),
    Unsupported(String),
    Permission(PermissionError),
    TimedOut,
    Exited,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}

enum Incoming {
    Message(Value),
    Failed(String),
    Eof,
}
struct Transport {
    writer: Arc<Mutex<ChildStdin>>,
    writer_busy: Arc<AtomicBool>,
    rx: Mutex<Receiver<Incoming>>,
    child: Arc<Mutex<Child>>,
    stderr: Arc<Mutex<StderrRing>>,
    stderr_stop: Arc<AtomicBool>,
    next_id: Mutex<u64>,
    operation: Mutex<()>,
}
impl Drop for Transport {
    fn drop(&mut self) {
        self.stderr_stop.store(true, Ordering::Release);
    }
}

struct StderrRing {
    bytes: std::collections::VecDeque<u8>,
    limit: usize,
    redactions: Vec<String>,
}
impl StderrRing {
    fn with_redactions(limit: usize, redactions: Vec<String>) -> Self {
        Self {
            bytes: std::collections::VecDeque::with_capacity(limit),
            limit,
            redactions,
        }
    }

    fn push(&mut self, input: &[u8]) {
        if self.limit == 0 {
            return;
        }
        let mut bytes = self.bytes.iter().copied().collect::<Vec<_>>();
        bytes.extend_from_slice(input);
        let text = String::from_utf8_lossy(&bytes);
        let redacted = crate::redact::scrub(&text, &self.redactions);
        let start = redacted.len().saturating_sub(self.limit);
        self.bytes.clear();
        self.bytes
            .extend(redacted.as_bytes()[start..].iter().copied());
    }

    fn excerpt(&self) -> String {
        let bytes = self.bytes.iter().copied().collect::<Vec<_>>();
        let raw = String::from_utf8_lossy(&bytes);
        crate::redact::sanitize_text(&crate::redact::scrub(&raw, &self.redactions), 2048, false)
    }
}

fn drain_stderr(mut stderr: impl Read, ring: Arc<Mutex<StderrRing>>, stop: Arc<AtomicBool>) {
    let mut buffer = [0u8; 1024];
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        match stderr.read(&mut buffer) {
            Ok(0) => return,
            Ok(size) => ring
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(&buffer[..size]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
}
#[derive(Clone)]
pub(crate) struct CancelHandle {
    writer: Arc<Mutex<ChildStdin>>,
    writer_busy: Arc<AtomicBool>,
    child: Arc<Mutex<Child>>,
}
pub(crate) struct Driver {
    transport: Arc<Transport>,
    capabilities: Mutex<Option<Capabilities>>,
    meta: HashMap<String, Value>,
}

impl Driver {
    /// Starts a headless ACP process with pipes and a cleared environment. The caller supplies
    /// only explicitly qualified environment entries; no shell or PTY is involved.
    pub(crate) fn spawn(
        profile: &Profile,
        cwd: &str,
        env: &HashMap<String, String>,
        redactions: &[String],
    ) -> Result<Self, Error> {
        profile
            .validate()
            .map_err(|e| Error::Protocol(e.to_string()))?;
        let mut cmd = Command::new(&profile.command[0]);
        cmd.args(&profile.command[1..])
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().map_err(|e| Error::Io(e.to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Io("ACP stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Io("ACP stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Io("ACP stderr unavailable".into()))?;
        let stderr_setup = rustix::fs::fcntl_getfl(&stderr).and_then(|flags| {
            rustix::fs::fcntl_setfl(&stderr, flags | rustix::fs::OFlags::NONBLOCK)
        });
        if let Err(error) = stderr_setup {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Io(format!("ACP stderr setup failed: {error}")));
        }
        let (tx, rx) = mpsc::sync_channel(MESSAGE_QUEUE);
        if let Err(error) = thread::Builder::new()
            .name("seyal-acp-reader".into())
            .spawn(move || read_messages(stdout, tx))
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Io(error.to_string()));
        }
        let stderr_ring = Arc::new(Mutex::new(StderrRing::with_redactions(
            STDERR_LIMIT,
            redactions.to_vec(),
        )));
        let stderr_stop = Arc::new(AtomicBool::new(false));
        if let Err(error) = thread::Builder::new()
            .name("seyal-acp-stderr".into())
            .spawn({
                let ring = stderr_ring.clone();
                let stop = stderr_stop.clone();
                move || drain_stderr(stderr, ring, stop)
            })
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Io(error.to_string()));
        }
        Ok(Self {
            transport: Arc::new(Transport {
                writer: Arc::new(Mutex::new(stdin)),
                rx: Mutex::new(rx),
                writer_busy: Arc::new(AtomicBool::new(false)),
                child: Arc::new(Mutex::new(child)),
                stderr: stderr_ring,
                stderr_stop,
                next_id: Mutex::new(1),
                operation: Mutex::new(()),
            }),
            capabilities: Mutex::new(None),
            meta: profile.meta.clone(),
        })
    }

    pub(crate) fn cancel_handle(&self) -> CancelHandle {
        CancelHandle {
            writer: self.transport.writer.clone(),
            writer_busy: self.transport.writer_busy.clone(),
            child: self.transport.child.clone(),
        }
    }
    pub(crate) fn process_id(&self) -> u32 {
        self.transport
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .id()
    }
    pub(crate) fn stderr_excerpt(&self) -> String {
        self.transport
            .stderr
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .excerpt()
    }
    pub(crate) fn process_is_running(&self) -> Result<bool, Error> {
        self.transport
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_wait()
            .map(|status| status.is_none())
            .map_err(|e| Error::Io(e.to_string()))
    }
    /// Kills and waits for this owned process group. An already-reaped leader makes its numeric
    /// process-group id unsafe to signal because the id may have been reused.
    pub(crate) fn stop_and_confirm(&self) -> Result<(), Error> {
        terminate_child_group(&self.transport.child)?;
        self.transport.stderr_stop.store(true, Ordering::Release);
        Ok(())
    }

    pub(crate) fn initialize(&self) -> Result<Capabilities, Error> {
        let response = self.call(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {"name":"Seyal","version":env!("CARGO_PKG_VERSION")},
                "clientCapabilities": {}
            }),
        )?;
        if response["protocolVersion"].as_u64() != Some(1) {
            return Err(Error::Protocol("agent did not negotiate ACP v1".into()));
        }
        let agent = &response["agentCapabilities"];
        let session = &agent["sessionCapabilities"];
        let caps = Capabilities {
            load_session: agent["loadSession"].as_bool().unwrap_or(false),
            resume: session["resume"].is_object(),
            close: session["close"].is_object(),
        };
        *self.capabilities.lock().unwrap_or_else(|p| p.into_inner()) = Some(caps.clone());
        Ok(caps)
    }

    pub(crate) fn new_session(&self, cwd: &str) -> Result<String, Error> {
        let meta = self.profile_meta();
        let r = self.call(
            "session/new",
            json!({"cwd":cwd,"mcpServers":[],"_meta":meta}),
        )?;
        r["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 1024)
            .map(str::to_owned)
            .ok_or_else(|| Error::Protocol("session/new returned invalid sessionId".into()))
    }

    fn profile_meta(&self) -> Value {
        serde_json::to_value(&self.meta).unwrap_or_else(|_| json!({}))
    }

    #[cfg(test)]
    pub(crate) fn prompt<F>(
        &self,
        binding: &Binding,
        text: &str,
        on_event: F,
    ) -> Result<TurnResult, Error>
    where
        F: FnMut(Event) -> Result<Option<PermissionDecision>, PermissionError>,
    {
        self.prompt_with_admission(binding, text, || {}, on_event)
    }

    #[cfg(test)]
    pub(crate) fn prompt_with_admission<F, A>(
        &self,
        binding: &Binding,
        text: &str,
        on_admitted: A,
        on_event: F,
    ) -> Result<TurnResult, Error>
    where
        F: FnMut(Event) -> Result<Option<PermissionDecision>, PermissionError>,
        A: FnOnce(),
    {
        self.prompt_with_admission_guarded(
            binding,
            text,
            on_admitted,
            |send| send(),
            |_, selected, write| write(selected),
            on_event,
        )
    }

    pub(crate) fn prompt_with_admission_guarded<F, A, G, H>(
        &self,
        binding: &Binding,
        text: &str,
        on_admitted: A,
        with_send_authority: G,
        mut with_permission_authority: H,
        mut on_event: F,
    ) -> Result<TurnResult, Error>
    where
        F: FnMut(Event) -> Result<Option<PermissionDecision>, PermissionError>,
        A: FnOnce(),
        G: FnOnce(&mut dyn FnMut() -> Result<u64, Error>) -> Result<u64, Error>,
        H: FnMut(
            &PermissionRequest,
            &mut Option<PermissionDecision>,
            &mut dyn FnMut(&Option<PermissionDecision>) -> Result<(), Error>,
        ) -> Result<(), Error>,
    {
        let _operation = self
            .transport
            .operation
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let session = binding.provider_session.as_str();
        if session.is_empty() || session.len() > 1024 || text.len() > 256 * 1024 {
            return Err(Error::Protocol("invalid session or prompt size".into()));
        }
        let request_params = json!({"sessionId":session,"prompt":[{"type":"text","text":text}]});
        let mut send = || self.request("session/prompt", request_params.clone());
        let id = with_send_authority(&mut send)?;
        on_admitted();
        let mut turn_messages = 0usize;
        let mut turn_bytes = 0usize;
        loop {
            let message = self.receive()?;
            turn_messages = turn_messages.saturating_add(1);
            turn_bytes = turn_bytes
                .saturating_add(serde_json::to_vec(&message).map_or(MAX_MESSAGE, |v| v.len()));
            if turn_messages > MAX_TURN_MESSAGES || turn_bytes > MAX_TURN_BYTES {
                return Err(Error::Protocol(
                    "ACP prompt exceeded its bounded response stream".into(),
                ));
            }
            if message.get("id") == Some(&json!(id))
                && (message.get("result").is_some() || message.get("error").is_some())
            {
                if message.get("result").is_some() == message.get("error").is_some() {
                    return Err(Error::Protocol(
                        "response must contain exactly one of result or error".into(),
                    ));
                }
                if let Some(e) = message.get("error") {
                    return Err(Error::Protocol(format!(
                        "session/prompt failed: {}",
                        e["message"].as_str().unwrap_or("agent error")
                    )));
                }
                let reason = message["result"]["stopReason"]
                    .as_str()
                    .filter(|s| {
                        matches!(
                            *s,
                            "end_turn"
                                | "max_tokens"
                                | "max_turn_requests"
                                | "refusal"
                                | "cancelled"
                        )
                    })
                    .ok_or_else(|| {
                        Error::Protocol("session/prompt returned an invalid stopReason".into())
                    })?;
                return Ok(TurnResult {
                    stop_reason: reason.to_owned(),
                });
            }
            if message.get("method").and_then(Value::as_str) == Some("session/update") {
                let p = &message["params"];
                let sid = p["sessionId"].as_str().unwrap_or("");
                if sid != session {
                    return Err(Error::Protocol(
                        "session/update has foreign sessionId".into(),
                    ));
                }
                let update = p.get("update").cloned().unwrap_or(Value::Null);
                let kind = update["sessionUpdate"].as_str().unwrap_or("unknown");
                if known_update(kind) {
                    on_event(Event::Update {
                        binding: binding.clone(),
                        update,
                    })
                    .map_err(Error::Permission)?;
                } else {
                    on_event(Event::UnknownUpdate {
                        binding: binding.clone(),
                        kind: kind.to_owned(),
                    })
                    .map_err(Error::Permission)?;
                }
            } else if message.get("method").and_then(Value::as_str)
                == Some("session/request_permission")
            {
                self.answer_permission(
                    &message,
                    binding,
                    &mut on_event,
                    &mut with_permission_authority,
                )?;
            } else if message.get("id").is_some() && message.get("method").is_some() {
                self.write(&json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32601,"message":"Method not found"}}))?;
            } else if message.get("id").is_some() {
                // The response is unrelated to our one in-flight prompt; duplicate or stale IDs
                // are a protocol error rather than a guessed completion.
                return Err(Error::Protocol(
                    "unsolicited response while awaiting prompt".into(),
                ));
            }
        }
    }

    fn answer_permission<F, H>(
        &self,
        m: &Value,
        binding: &Binding,
        callback: &mut F,
        with_authority: &mut H,
    ) -> Result<(), Error>
    where
        F: FnMut(Event) -> Result<Option<PermissionDecision>, PermissionError> + ?Sized,
        H: FnMut(
                &PermissionRequest,
                &mut Option<PermissionDecision>,
                &mut dyn FnMut(&Option<PermissionDecision>) -> Result<(), Error>,
            ) -> Result<(), Error>
            + ?Sized,
    {
        let sid = m["params"]["sessionId"].as_str().unwrap_or("");
        let req_id = m
            .get("id")
            .cloned()
            .ok_or_else(|| Error::Protocol("permission request omitted id".into()))?;
        let valid_id = match &req_id {
            Value::String(id) => {
                !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
            }
            Value::Number(number) => number.is_i64() || number.is_u64(),
            _ => false,
        };
        if !valid_id {
            return Err(Error::Protocol("permission request has invalid id".into()));
        }
        if sid != binding.provider_session {
            return Err(Error::Protocol(
                "permission request has foreign sessionId".into(),
            ));
        }
        let opts = m["params"]["options"]
            .as_array()
            .ok_or_else(|| Error::Protocol("permission options missing".into()))?;
        if opts.len() > 64 {
            return Err(Error::Protocol("too many permission options".into()));
        }
        let mut parsed = Vec::with_capacity(opts.len());
        for opt in opts {
            let id = opt["optionId"]
                .as_str()
                .ok_or_else(|| Error::Protocol("permission option missing optionId".into()))?;
            if id.is_empty()
                || id.len() > 256
                || parsed.iter().any(|p: &PermissionOption| p.option_id == id)
            {
                return Err(Error::Protocol(
                    "invalid or duplicate permission optionId".into(),
                ));
            }
            parsed.push(PermissionOption {
                option_id: id.to_owned(),
                name: opt["name"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(256)
                    .collect(),
                kind: opt["kind"].as_str().unwrap_or("").to_owned(),
            });
        }
        let request = PermissionRequest {
            binding: binding.clone(),
            request_id: req_id.clone(),
            tool_call: m["params"]["toolCall"].clone(),
            options: parsed,
        };
        let selected = match callback(Event::PermissionRequest(request.clone())) {
            Ok(decision) => decision,
            Err(why) => {
                self.write(&json!({"jsonrpc":"2.0","id":req_id,"result":{"outcome":{"outcome":"cancelled"}}}))?;
                return Err(Error::Permission(why));
            }
        };
        let mut selected = selected.filter(|decision| request.accepted_option(decision).is_some());
        let mut write_response = |decision: &Option<PermissionDecision>| {
            let option = decision
                .as_ref()
                .and_then(|decision| request.accepted_option(decision));
            let outcome = option
                .map(|option_id| json!({"outcome":"selected","optionId":option_id}))
                .unwrap_or_else(|| json!({"outcome":"cancelled"}));
            self.write(&json!({"jsonrpc":"2.0","id":req_id,"result":{"outcome":outcome}}))
        };
        with_authority(&request, &mut selected, &mut write_response)
    }

    pub(crate) fn resume(&self, session: &str, cwd: &str) -> Result<(), Error> {
        let caps = self
            .capabilities
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or_else(|| Error::Protocol("initialize must precede resume".into()))?;
        if !caps.resume {
            return Err(Error::Unsupported("session/resume not advertised".into()));
        }
        self.call("session/resume", json!({"sessionId":session,"cwd":cwd}))
            .map(|_| ())
    }
    #[cfg(test)]
    pub(crate) fn load(&self, session: &str, cwd: &str) -> Result<(), Error> {
        let caps = self
            .capabilities
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or_else(|| Error::Protocol("initialize must precede load".into()))?;
        if !caps.load_session {
            return Err(Error::Unsupported("session/load not advertised".into()));
        }
        self.call(
            "session/load",
            json!({"sessionId":session,"cwd":cwd,"mcpServers":[]}),
        )
        .map(|_| ())
    }
    pub(crate) fn close(&self, session: &str) -> Result<(), Error> {
        let caps = self
            .capabilities
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or_else(|| Error::Protocol("initialize must precede close".into()))?;
        if !caps.close {
            return Err(Error::Unsupported("session/close not advertised".into()));
        }
        self.call("session/close", json!({"sessionId":session}))
            .map(|_| ())
    }

    fn request(&self, method: &str, params: Value) -> Result<u64, Error> {
        let mut n = self
            .transport
            .next_id
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let id = *n;
        *n = n
            .checked_add(1)
            .ok_or_else(|| Error::Protocol("request id exhausted".into()))?;
        self.write(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        Ok(id)
    }
    fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        let _operation = self
            .transport
            .operation
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let id = self.request(method, params)?;
        loop {
            let message = self.receive_timeout(CONTROL_TIMEOUT)?;
            if message.get("id") == Some(&json!(id))
                && (message.get("result").is_some() || message.get("error").is_some())
            {
                if let Some(e) = message.get("error") {
                    return Err(Error::Protocol(format!(
                        "{method} failed: {}",
                        e["message"].as_str().unwrap_or("agent error")
                    )));
                }
                return Ok(message["result"].clone());
            }
            if let Some(m) = message["method"].as_str() {
                if m == "session/update" && message.get("id").is_some() {
                    return Err(Error::Protocol(
                        "session/update must be a notification".into(),
                    ));
                }
                if m == "session/request_permission" {
                    let id = message["id"].clone();
                    self.write(&json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}}))?;
                } else if message.get("id").is_some() {
                    self.write(&json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32601,"message":"Method not found"}}))?;
                }
            } else if message.get("id").is_some() {
                return Err(Error::Protocol(
                    "unsolicited or stale response during ACP call".into(),
                ));
            } else {
                return Err(Error::Protocol("invalid ACP JSON-RPC envelope".into()));
            }
        }
    }
    fn receive(&self) -> Result<Value, Error> {
        match self
            .transport
            .rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recv()
        {
            Ok(Incoming::Message(v)) => Ok(v),
            Ok(Incoming::Failed(e)) => Err(Error::Protocol(e)),
            Ok(Incoming::Eof) | Err(_) => Err(Error::Exited),
        }
    }
    fn receive_timeout(&self, timeout: std::time::Duration) -> Result<Value, Error> {
        match self
            .transport
            .rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recv_timeout(timeout)
        {
            Ok(Incoming::Message(v)) => Ok(v),
            Ok(Incoming::Failed(e)) => Err(Error::Protocol(e)),
            Ok(Incoming::Eof) | Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Exited),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::TimedOut),
        }
    }
    fn write(&self, v: &Value) -> Result<(), Error> {
        write_message(
            &self.transport.writer,
            &self.transport.writer_busy,
            &self.transport.child,
            v,
        )
    }
}

impl CancelHandle {
    /// Sends the ACP cancellation notification. The prompt call remains pending until its
    /// correlated terminal `session/prompt` response arrives.
    pub(crate) fn cancel(&self, session: &str) -> Result<(), Error> {
        if session.is_empty() || session.len() > 1024 {
            return Err(Error::Protocol("invalid session id".into()));
        }
        write_message(
            &self.writer,
            &self.writer_busy,
            &self.child,
            &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
        )
    }
}

fn write_message(
    writer: &Arc<Mutex<ChildStdin>>,
    busy: &Arc<AtomicBool>,
    child: &Arc<Mutex<Child>>,
    v: &Value,
) -> Result<(), Error> {
    let mut bytes = serde_json::to_vec(v).map_err(|e| Error::Protocol(e.to_string()))?;
    if bytes.len() > MAX_MESSAGE {
        return Err(Error::Protocol("outgoing ACP message exceeds 8 MiB".into()));
    }
    bytes.push(b'\n');
    if busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        let _ = terminate_child(child);
        return Err(Error::TimedOut);
    }
    let busy_worker = busy.clone();
    let writer = writer.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("seyal-acp-writer".into())
        .spawn(move || {
            struct BusyReset(Arc<AtomicBool>);
            impl Drop for BusyReset {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _reset = BusyReset(busy_worker);
            let result = {
                let mut writer = writer.lock().unwrap_or_else(|p| p.into_inner());
                writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .map_err(|error| error.to_string())
            };
            let _ = tx.send(result);
        });
    if let Err(error) = spawned {
        busy.store(false, Ordering::Release);
        return Err(Error::Io(error.to_string()));
    }
    match rx.recv_timeout(WRITE_TIMEOUT) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(Error::Io(error)),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let _ = terminate_child(child);
            Err(Error::TimedOut)
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Exited),
    }
}

fn terminate_child(child: &Arc<Mutex<Child>>) -> Result<(), Error> {
    terminate_child_group(child)
}

fn terminate_child_group(child: &Arc<Mutex<Child>>) -> Result<(), Error> {
    let mut child = child.lock().unwrap_or_else(|p| p.into_inner());
    let pgid = i32::try_from(child.id())
        .map_err(|_| Error::Protocol("ACP process id is out of range".into()))?;
    if child
        .try_wait()
        .map_err(|e| Error::Io(e.to_string()))?
        .is_some()
    {
        return if crate::platform::sys::group_exists(pgid) {
            Err(Error::Exited)
        } else {
            Ok(())
        };
    }
    if let Err(error) = crate::platform::sys::signal_group(pgid, rustix::process::Signal::KILL)
        && crate::platform::sys::group_exists(pgid)
    {
        return Err(Error::Io(error.to_string()));
    }
    child.wait().map_err(|e| Error::Io(e.to_string()))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while crate::platform::sys::group_exists(pgid) {
        if std::time::Instant::now() >= deadline {
            return Err(Error::TimedOut);
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(())
}

fn read_messages(stdout: impl Read, tx: SyncSender<Incoming>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        loop {
            let buf = match reader.fill_buf() {
                Ok(b) => b,
                Err(e) => {
                    let _ = tx.send(Incoming::Failed(e.to_string()));
                    return;
                }
            };
            if buf.is_empty() {
                let _ = tx.send(if line.is_empty() {
                    Incoming::Eof
                } else {
                    Incoming::Failed("truncated ACP message".into())
                });
                return;
            }
            let take = buf
                .iter()
                .position(|b| *b == b'\n')
                .map(|i| i + 1)
                .unwrap_or(buf.len());
            if line.len().saturating_add(take) > MAX_MESSAGE {
                let _ = tx.send(Incoming::Failed(
                    "incoming ACP message exceeds 8 MiB".into(),
                ));
                return;
            }
            line.extend_from_slice(&buf[..take]);
            reader.consume(take);
            if line.last() == Some(&b'\n') {
                break;
            }
        }
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let value: Value = match serde_json::from_slice::<Value>(&line) {
            Ok(v) if valid_rpc_message(&v) => v,
            _ => {
                let _ = tx.send(Incoming::Failed("malformed ACP JSON-RPC message".into()));
                return;
            }
        };
        if tx.send(Incoming::Message(value)).is_err() {
            return;
        }
    }
}

fn valid_rpc_id(value: &Value) -> bool {
    match value {
        Value::String(id) => !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control),
        Value::Number(number) => number.is_i64() || number.is_u64(),
        _ => false,
    }
}

fn valid_rpc_message(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if value["jsonrpc"] != "2.0" {
        return false;
    }
    match value.get("method") {
        Some(Value::String(method)) if !method.is_empty() && method.len() <= 128 => {
            !object.contains_key("result")
                && !object.contains_key("error")
                && value.get("params").is_none_or(Value::is_object)
                && value.get("id").is_none_or(valid_rpc_id)
        }
        Some(_) => false,
        None => {
            object.contains_key("id")
                && value.get("id").is_some_and(valid_rpc_id)
                && object.contains_key("result") != object.contains_key("error")
        }
    }
}

fn known_update(kind: &str) -> bool {
    matches!(
        kind,
        "user_message_chunk"
            | "agent_message_chunk"
            | "agent_thought_chunk"
            | "tool_call"
            | "tool_call_update"
            | "plan"
            | "current_mode_update"
            | "config_option_update"
            | "session_info_update"
            | "usage_update"
            | "available_commands_update"
            | "subagent_update"
            | "session_message"
            | "session_message_chunk"
            | "compaction_update"
            | "compaction_summary_chunk"
            | "notice"
    )
}

impl Drop for Driver {
    fn drop(&mut self) {
        let _ = terminate_child_group(&self.transport.child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schema_is_the_pinned_official_v1_document() {
        let schema: Value = serde_json::from_str(include_str!("schema-v1.39.1.json")).unwrap();
        assert_eq!(schema["title"], "Agent Client Protocol");
        assert_eq!(
            schema["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
        assert!(schema["$defs"]["InitializeRequest"].is_object());
        assert!(schema["$defs"]["PromptResponse"].is_object());
        assert!(schema["$defs"]["RequestPermissionRequest"].is_object());
    }
    #[test]
    fn profile_argv_is_literal_bounded_and_takeover_pinned() {
        let good = Profile {
            command: vec!["bob".into(), "acp".into()],
            takeover: Some(vec!["bob".into(), "--resume".into(), "{session}".into()]),
            meta: HashMap::new(),
            permissions: vec![],
        };
        assert!(good.validate().is_ok());
        let bad = Profile {
            command: vec!["bob".into()],
            takeover: Some(vec!["bob".into(), "--resume".into()]),
            meta: HashMap::new(),
            permissions: vec![],
        };
        assert!(bad.validate().is_err());
        for takeover in [
            vec!["/bin/sh".into(), "-c".into(), "resume {session}".into()],
            vec!["{session}".into(), "--resume".into()],
            vec!["agent".into(), "--resume={session}".into()],
        ] {
            let unsafe_profile = Profile {
                takeover: Some(takeover),
                ..good.clone()
            };
            assert!(unsafe_profile.validate().is_err());
        }
    }
    #[test]
    fn permission_decisions_bind_all_identity_and_exact_option_id() {
        let binding = Binding {
            run_id: "run-a".into(),
            connection_id: "conn-a".into(),
            session: "session-a".into(),
            provider_session: "provider-a".into(),
            generation: 3,
        };
        let request = PermissionRequest {
            binding: binding.clone(),
            request_id: json!(9),
            tool_call: json!({}),
            options: vec![PermissionOption {
                option_id: "allow-once".into(),
                name: "Allow once".into(),
                kind: "allow_once".into(),
            }],
        };
        let accepted = request.decision(Some("allow-once".into()));
        assert_eq!(request.accepted_option(&accepted), Some("allow-once"));
        let mut foreign = accepted.clone();
        foreign.binding.connection_id = "conn-b".into();
        assert_eq!(request.accepted_option(&foreign), None);
        let mut stale = accepted.clone();
        stale.binding.generation += 1;
        assert_eq!(request.accepted_option(&stale), None);
        let mut wrong = accepted;
        wrong.option_id = Some("allow-always".into());
        assert_eq!(request.accepted_option(&wrong), None);
    }
    #[test]
    fn reader_rejects_oversize_and_malformed_messages() {
        let (tx, rx) = mpsc::sync_channel(2);
        read_messages(std::io::Cursor::new(vec![b'x'; MAX_MESSAGE + 2]), tx);
        assert!(matches!(rx.recv().unwrap(), Incoming::Failed(_)));
    }

    #[test]
    fn reader_validates_rpc_shapes_and_rejects_fractional_ids() {
        assert!(valid_rpc_message(
            &json!({"jsonrpc":"2.0","id":1,"result":{}})
        ));
        assert!(valid_rpc_message(
            &json!({"jsonrpc":"2.0","method":"session/update","params":{}})
        ));
        assert!(!valid_rpc_message(
            &json!({"jsonrpc":"2.0","id":1,"result":{},"error":{}})
        ));
        assert!(!valid_rpc_message(
            &json!({"jsonrpc":"2.0","id":1.5,"result":{}})
        ));
        assert!(!valid_rpc_message(
            &json!({"jsonrpc":"2.0","method":"session/update","id":null,"params":{}})
        ));
    }

    #[test]
    fn stale_or_duplicate_response_id_fails_the_handshake() {
        let d = fixture(
            "read line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":99,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}}'",
        );
        assert!(matches!(d.initialize(), Err(Error::Protocol(_))));
    }

    #[test]
    fn cancel_while_permission_waits_returns_cancelled_without_approval() {
        let d = Arc::new(fixture(&format!(
            "{INIT} read prompt; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":77,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"fixture-session\",\"toolCall\":{{}},\"options\":[{{\"optionId\":\"allow-once\",\"name\":\"Allow once\",\"kind\":\"allow_once\"}}]}}}}'; read cancel; read decision; case $decision in *'\"outcome\":\"cancelled\"'*) ;; *) exit 8 ;; esac; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"cancelled\"}}}}'"
        )));
        d.initialize().unwrap();
        let sid = d.new_session("/").unwrap();
        let binding = Binding {
            run_id: "run-permission-cancel".into(),
            connection_id: "conn-permission-cancel".into(),
            session: sid.clone(),
            provider_session: sid.clone(),
            generation: 7,
        };
        let cancel = d.cancel_handle();
        let (seen_tx, seen_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let worker = d.clone();
        let join = thread::spawn(move || {
            worker.prompt(&binding, "hello", |event| {
                if let Event::PermissionRequest(request) = event {
                    seen_tx.send(request).unwrap();
                    release_rx.recv().unwrap();
                    Ok(None)
                } else {
                    Ok(None)
                }
            })
        });
        seen_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        cancel.cancel(&sid).unwrap();
        release_tx.send(()).unwrap();
        assert_eq!(join.join().unwrap().unwrap().stop_reason, "cancelled");
    }

    #[test]
    fn child_that_stops_reading_stdin_is_killed_after_bounded_write() {
        let d = fixture(&format!("{INIT} while :; do :; done"));
        d.initialize().unwrap();
        let sid = d.new_session("/").unwrap();
        let binding = Binding {
            run_id: "run-stalled-writer".into(),
            connection_id: "conn-stalled-writer".into(),
            session: sid.clone(),
            provider_session: sid,
            generation: 1,
        };
        let prompt = "x".repeat(256 * 1024);
        assert!(matches!(
            d.prompt(&binding, &prompt, |_| Ok(None)),
            Err(Error::TimedOut)
        ));
        assert!(!d.process_is_running().unwrap());
    }
    #[test]
    fn bounded_write_failure_kills_and_confirms_the_owned_process_group() {
        let d = fixture(&format!("{INIT} sleep 60 & wait"));
        d.initialize().unwrap();
        let sid = d.new_session("/").unwrap();
        let pgid = i32::try_from(d.process_id()).unwrap();
        let binding = Binding {
            run_id: "run-stalled-group".into(),
            connection_id: "conn-stalled-group".into(),
            session: sid.clone(),
            provider_session: sid,
            generation: 1,
        };
        let prompt = "x".repeat(256 * 1024);
        assert!(matches!(
            d.prompt(&binding, &prompt, |_| Ok(None)),
            Err(Error::TimedOut)
        ));
        assert!(!crate::platform::sys::group_exists(pgid));
    }
    #[test]
    fn an_already_exited_group_is_confirmed_without_signalling_its_numeric_id() {
        let d = fixture("exit 0");
        for _ in 0..100 {
            if !d.process_is_running().unwrap() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!d.process_is_running().unwrap());
        assert!(d.stop_and_confirm().is_ok());
    }

    fn fixture(script: &str) -> Driver {
        let profile = Profile {
            command: vec!["/bin/sh".into(), "-c".into(), script.into()],
            takeover: None,
            meta: HashMap::new(),
            permissions: vec![],
        };
        Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap()
    }

    #[test]
    fn stderr_ring_redacts_split_lines_and_keeps_only_bounded_tail() {
        let mut ring = StderrRing::with_redactions(64, Vec::new());
        ring.push(b"api_");
        ring.push(b"key: credential-value\n");
        let excerpt = ring.excerpt();
        assert!(excerpt.contains("[redacted]"), "{excerpt}");
        assert!(!excerpt.contains("credential-value"));

        let mut small = StderrRing::with_redactions(4, Vec::new());
        small.push(b"abc");
        small.push(b"def");
        assert_eq!(small.bytes.len(), 4);
        assert_eq!(small.bytes.iter().copied().collect::<Vec<_>>(), b"cdef");

        let mut truncated = StderrRing::with_redactions(16, Vec::new());
        truncated.push(b"1234567890 api_");
        truncated.push(b"key: hidden-value");
        let truncated_excerpt = truncated.excerpt();
        assert!(
            !truncated_excerpt.contains("hidden-value"),
            "{truncated_excerpt}"
        );

        let mut custom = StderrRing::with_redactions(16, vec!["local-secret".into()]);
        custom.push(b"prefix local-");
        custom.push(b"secret suffix");
        assert!(!custom.excerpt().contains("local-secret"));
    }

    #[test]
    fn stderr_drain_stops_without_waiting_for_an_inherited_open_pipe() {
        use std::os::unix::net::UnixStream;

        let (reader, _writer) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let ring = Arc::new(Mutex::new(StderrRing::with_redactions(
            STDERR_LIMIT,
            Vec::new(),
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let drain = thread::spawn(move || {
            drain_stderr(reader, ring, thread_stop);
            let _ = tx.send(());
        });
        thread::sleep(std::time::Duration::from_millis(30));
        stop.store(true, Ordering::Release);
        rx.recv_timeout(std::time::Duration::from_millis(250))
            .expect("nonblocking stderr drain did not stop");
        drain.join().unwrap();
    }

    const INIT: &str = "read line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}}'; read line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"fixture-session\"}}';";
    #[test]
    fn initialization_advertises_no_client_capabilities() {
        let d = fixture(
            r#"read line; case $line in *'"clientCapabilities":{}'*) ;; *) exit 7 ;; esac; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}'"#,
        );
        assert!(!d.initialize().unwrap().close);
    }
    #[test]
    fn resume_is_capability_gated_and_does_not_replay_pre_response_updates() {
        let d = fixture(
            r#"read line; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}}'; read line; printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"provider-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"historical"}}}}'; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}'; read line; printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"provider-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"current"}}}}'; printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'"#,
        );
        let caps = d.initialize().unwrap();
        assert!(caps.resume);
        d.resume("provider-session", "/").unwrap();
        let binding = Binding {
            run_id: "run-resume".into(),
            connection_id: "connection-resume".into(),
            session: "acp-core-session".into(),
            provider_session: "provider-session".into(),
            generation: 2,
        };
        let mut chunks = Vec::new();
        d.prompt(&binding, "continue", |event| {
            if let Event::Update { update, .. } = event {
                chunks.push(
                    update["content"]["text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                );
            }
            Ok(None)
        })
        .unwrap();
        assert_eq!(chunks, ["current"]);
    }

    #[test]
    fn prompt_admission_is_signalled_after_the_request_is_written() {
        let d = fixture(&format!(
            "{INIT} read line; read cancel; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"cancelled\"}}}}'"
        ));
        d.initialize().unwrap();
        let sid = d.new_session("/").unwrap();
        let binding = Binding {
            run_id: "run-admit".into(),
            connection_id: "conn-admit".into(),
            session: sid.clone(),
            provider_session: sid.clone(),
            generation: 1,
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker = Arc::new(d);
        let cancel = worker.cancel_handle();
        let cloned = worker.clone();
        let join = thread::spawn(move || {
            let result = cloned.prompt_with_admission(
                &binding,
                "hello",
                || {
                    let _ = tx.send(());
                },
                |_| Ok(None),
            );
            let _ = done_tx.send(result.is_ok());
        });
        rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap();
        assert_eq!(
            done_rx.recv_timeout(std::time::Duration::from_millis(10)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        cancel.cancel(&sid).unwrap();
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap()
        );
        join.join().unwrap();
    }
    #[test]
    fn handshake_session_prompt_events_and_exact_permission_option() {
        let d = fixture(&format!(
            "{INIT} read line; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"fixture-session\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"ok\"}}}}}}}}'; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"fixture-session\",\"toolCall\":{{}},\"options\":[{{\"optionId\":\"allow-once\",\"name\":\"Allow once\",\"kind\":\"allow_once\"}},{{\"optionId\":\"deny\",\"name\":\"Deny\",\"kind\":\"reject_once\"}}]}}}}'; read decision; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"end_turn\"}}}}'"
        ));
        let caps = d.initialize().unwrap();
        assert!(!caps.load_session && !caps.resume && !caps.close);
        assert!(matches!(
            d.resume("fixture-session", "/"),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            d.load("fixture-session", "/"),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            d.close("fixture-session"),
            Err(Error::Unsupported(_))
        ));
        let sid = d.new_session("/").unwrap();
        assert_eq!(sid, "fixture-session");
        let binding = Binding {
            run_id: "run-1".into(),
            connection_id: "connection-1".into(),
            session: sid.clone(),
            provider_session: sid.clone(),
            generation: 4,
        };
        let mut seen = 0;
        let result = d
            .prompt(&binding, "hello", |event| match event {
                Event::Update { binding: b, update } => {
                    assert_eq!(b, binding);
                    assert_eq!(update["sessionUpdate"], "agent_message_chunk");
                    seen += 1;
                    Ok(None)
                }
                Event::PermissionRequest(request) => {
                    assert_eq!(request.binding, binding);
                    assert_eq!(request.options.len(), 2);
                    seen += 1;
                    Ok(Some(request.decision(Some("allow-once".into()))))
                }
                Event::UnknownUpdate { .. } => panic!("unexpected unknown update"),
            })
            .unwrap();
        assert_eq!(result.stop_reason, "end_turn");
        assert_eq!(seen, 2);
    }
    #[test]
    fn foreign_session_update_is_a_protocol_error() {
        let d = fixture(&format!(
            "{INIT} read line; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"other-session\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\"}}}}}}'"
        ));
        d.initialize().unwrap();
        let sid = d.new_session("/").unwrap();
        let binding = Binding {
            run_id: "run-1".into(),
            connection_id: "connection-1".into(),
            session: sid,
            provider_session: "fixture-session".into(),
            generation: 1,
        };
        assert!(matches!(
            d.prompt(&binding, "hello", |_| Ok(None)),
            Err(Error::Protocol(_))
        ));
    }
    #[test]
    fn cloned_cancel_handle_sends_notification_and_prompt_waits_for_terminal() {
        let d = Arc::new(fixture(&format!(
            "{INIT} read line; read cancel; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"cancelled\"}}}}'"
        )));
        d.initialize().unwrap();
        let sid = d.new_session("/").unwrap();
        let cancel = d.cancel_handle();
        let binding = Binding {
            run_id: "run-1".into(),
            connection_id: "connection-1".into(),
            session: sid.clone(),
            provider_session: sid.clone(),
            generation: 1,
        };
        let (admitted_tx, admitted_rx) = mpsc::sync_channel(1);
        let worker = d.clone();
        let join = thread::spawn(move || {
            worker.prompt_with_admission(
                &binding,
                "hello",
                || {
                    let _ = admitted_tx.send(());
                },
                |_| Ok(None),
            )
        });
        admitted_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        cancel.cancel(&sid).unwrap();
        assert_eq!(join.join().unwrap().unwrap().stop_reason, "cancelled");
    }
}
