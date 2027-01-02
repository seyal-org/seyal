//! Bounded Agent Client Protocol v1 driver. This module owns the protocol and child process;
//! Core callers own run identity, persistence, permission decisions, and event projection.
//!
//! Wire contract: official ACP schema v1.39.1, pinned at
//! `agentclientprotocol/agent-client-protocol@ab8f3f9691c6f31a79acd98ac5163244b5553f7b`.

mod edit_reports;
pub(crate) mod managed;
pub(crate) use edit_reports::EditReport;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EditReport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileValidationError {
    Command,
    Takeover,
    Permissions,
    Meta,
    Edit,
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
            Self::Edit => {
                "edit requires a tool_call or tool_call_update event with a bounded path selector"
            }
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
        if self.edit.as_ref().is_some_and(|edit| !edit.valid()) {
            return Err(ProfileValidationError::Edit);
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
    /// A valid JSON-RPC error correlated to the exact in-flight prompt request.
    PromptFailed,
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
    edit: Option<EditReport>,
    pending_edits: Mutex<edit_reports::PendingEdits>,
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
            edit: profile.edit.clone(),
            pending_edits: Mutex::default(),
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
            |enqueue| enqueue().and_then(PromptWrite::finish),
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
        G: FnOnce(&mut dyn FnMut() -> Result<PromptWrite, Error>) -> Result<u64, Error>,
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
        let mut enqueue = || {
            let id = self.request_id()?;
            let pending = enqueue_message(
                &self.transport.writer,
                &self.transport.writer_busy,
                &json!({"jsonrpc":"2.0","id":id,"method":"session/prompt","params":request_params}),
            );
            Ok(PromptWrite {
                id,
                pending,
                child: self.transport.child.clone(),
            })
        };
        let id = with_send_authority(&mut enqueue)?;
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
                    if !valid_rpc_error(e) {
                        return Err(Error::Protocol(
                            "session/prompt returned a malformed error response".into(),
                        ));
                    }
                    return Err(Error::PromptFailed);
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

    fn request_id(&self) -> Result<u64, Error> {
        let mut n = self
            .transport
            .next_id
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let id = *n;
        *n = n
            .checked_add(1)
            .ok_or_else(|| Error::Protocol("request id exhausted".into()))?;
        Ok(id)
    }
    fn request(&self, method: &str, params: Value) -> Result<u64, Error> {
        let id = self.request_id()?;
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

fn valid_rpc_error(value: &Value) -> bool {
    value.as_object().is_some_and(|error| {
        error.get("code").is_some_and(|code| {
            code.as_number()
                .is_some_and(|number| number.is_i64() || number.is_u64())
        }) && error.get("message").is_some_and(Value::is_string)
    })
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

type WriteResult = mpsc::Receiver<Result<(), String>>;

/// Scheduling is the prompt's enqueue point. Wait for pipe I/O after releasing caller locks.
pub(crate) struct PromptWrite {
    id: u64,
    pending: Result<WriteResult, Error>,
    child: Arc<Mutex<Child>>,
}

impl PromptWrite {
    fn finish(self) -> Result<u64, Error> {
        finish_write(self.pending, &self.child)?;
        Ok(self.id)
    }
}

fn write_message(
    writer: &Arc<Mutex<ChildStdin>>,
    busy: &Arc<AtomicBool>,
    child: &Arc<Mutex<Child>>,
    v: &Value,
) -> Result<(), Error> {
    finish_write(enqueue_message(writer, busy, v), child)
}

fn enqueue_message(
    writer: &Arc<Mutex<ChildStdin>>,
    busy: &Arc<AtomicBool>,
    v: &Value,
) -> Result<WriteResult, Error> {
    let mut bytes = serde_json::to_vec(v).map_err(|e| Error::Protocol(e.to_string()))?;
    if bytes.len() > MAX_MESSAGE {
        return Err(Error::Protocol("outgoing ACP message exceeds 8 MiB".into()));
    }
    bytes.push(b'\n');
    if busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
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
    Ok(rx)
}

fn finish_write(
    pending: Result<WriteResult, Error>,
    child: &Arc<Mutex<Child>>,
) -> Result<(), Error> {
    let rx = match pending {
        Err(Error::TimedOut) => {
            let _ = terminate_child(child);
            return Err(Error::TimedOut);
        }
        result => result?,
    };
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
#[path = "tests.rs"]
mod tests;
