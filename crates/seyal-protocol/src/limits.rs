//! Byte budgets for every serialized boundary. Sender and receiver use these same named values,
//! so a limit is never a private guess of one side. Values and their measurements are recorded in
//! `docs/limits.md`.
//!
//! A frame is classed by the method it carries. The receiver of a request knows the class from
//! the method only after parsing, so requests are read under [`CONTROL_FRAME_BYTES`] (bulk data
//! never travels in a control frame: see the `bulk.*` actions); a client reading a reply knows the
//! method it asked and reads under that method's class.

/// Largest control request or reply body (every method not listed below).
pub const CONTROL_FRAME_BYTES: usize = 64 * 1024;
/// Largest body of one user-input message (`text` of `session.send_text`, `session.type_text`,
/// `session.paste`). Longer input goes through `bulk.*` chunks.
pub const INPUT_MESSAGE_BYTES: usize = 16 * 1024;
/// Largest inline `diagnostics.bundle` reply (#539). A hard limit, so the rest of a control
/// frame is left for the client section `app.diagnostics` adds and for the reply envelope.
pub const DIAGNOSTICS_INLINE_BYTES: usize = 48 * 1024;
/// Agents, detections and resource sessions in the inline `diagnostics.bundle`.
pub const DIAGNOSTICS_INLINE_LIST: usize = 32;
/// Live connections, and the newest finished ones, in the inline `diagnostics.bundle`.
pub const DIAGNOSTICS_INLINE_CONNECTIONS: usize = 16;
/// One text value in the inline `diagnostics.bundle`, in characters (`…` is added after a cut).
pub const DIAGNOSTICS_INLINE_TEXT_CHARS: usize = 160;
/// The last items kept of a list inside one row of the inline `diagnostics.bundle` (a
/// detection's newest evidence lines).
pub const DIAGNOSTICS_INLINE_NESTED: usize = 8;
/// Largest UTF-8 value of a text setting.
pub const SETTING_TEXT_BYTES: usize = 1024;
/// Largest metadata reply (layout, listings, the registry's own documentation, event batches).
/// 512 KiB, not the provisional 256: `capability.list` measures 350 KiB, `api.schema` 297 KiB and
/// `actions.list` 289 KiB today and grow with the registry (`docs/limits.md`).
pub const METADATA_FRAME_BYTES: usize = 512 * 1024;
/// Largest event batch one `events.poll` returns (the provisional 256 KiB per metadata/event
/// payload holds for events).
pub const EVENT_BATCH_BYTES: usize = 256 * 1024;
/// Largest screen reply (`screen.sync` frames, `screen.image` chunks).
pub const SCREEN_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// The contract's hard ceiling for any frame body: the largest class. A header above it is
/// refused before a byte of body is read.
pub const MAX_FRAME_BYTES: usize = SCREEN_FRAME_BYTES;
/// Same ceiling under its other name.
pub const MAX_FRAME: usize = MAX_FRAME_BYTES;

/// Deepest JSON nesting a frame may have. Checked on the raw bytes before parsing, so a hostile
/// frame cannot make the parser build a deep value.
pub const MAX_JSON_DEPTH: usize = 64;

/// Largest `data` of one event; a bigger one is replaced by `{truncated, bytes}` when emitted.
pub const EVENT_DATA_BYTES: usize = 64 * 1024;

/// The longest any wait (`timeout_ms`, `wait_ms`) a service honours; a request asking for more is
/// clamped. The client's reply deadline and the service's pool share this one value.
pub const MAX_WAIT_MS: u64 = 600_000;

/// Methods that wait for something (an event, a screen change, a state, an answer). They hold a
/// slot in the service's waiting pool, not the pool control requests need, and their reply may
/// legitimately take up to [`MAX_WAIT_MS`] even when they carry no `timeout_ms` (they have a
/// default wait).
pub const WAITING_METHODS: &[&str] = &[
    "events.poll",
    "screen.sync",
    "session.wait",
    "job.wait",
    "job.match",
    "request.wait",
    "agent.wait",
    "agent.await",
    "run.scan",
    "run.resume",
    "run.takeover",
    // An adapter close can wait for a negotiated session close and bounded process shutdown.
    "agent.close",
    "run.changes",
    // Waits up to 5 s for a delivery that is writing its text before it stops the agent.
    "agent.task_cancel",
    "agent.prompt",
    "agent.cancel",
    "agent.wait_regex",
    "session.run",
    "remote.exec",
    "remote.read_file",
    "remote.write_file",
    "script.invoke",
    "script.exec",
    "gate.run",
    "fan.verify",
    "host.copy_to",
    "host.copy_from",
    "host.connect",
    "host.check",
    "host.exec",
    "host.api",
    "host.ports",
    "schedule.tick",
    "tool.call",
    "browser.open",
    "browser.navigate",
    "browser.wait",
    "browser.events",
    "browser.pick",
];

/// True when `method` is in [`WAITING_METHODS`].
pub fn is_waiting(method: &str) -> bool {
    WAITING_METHODS.contains(&method)
}

/// Whether one request waits and so belongs in the waiting pool. A method in [`WAITING_METHODS`]
/// waits unless its parameters say it answers at once; a few control methods wait only when their
/// parameters ask for it. The service, its MCP adapter and clients all decide with this one
/// function, so a request is never a wait on one side and a control request on the other.
///
/// - A structured launch negotiates with a child process. A PTY start waits for a settled
///   first screen only with `wait_ready: true` (up to 60 s).
/// - `agent.delegate` with a `prompt` waits for the child to be ready and the prompt submitted.
/// - `agent.cancel` with `wait_ms: 0` sends the cancel and answers at once without waiting to see
///   the agent stop, so it stays a control request even when every wait slot is taken.
pub fn request_waits(method: &str, params: &serde_json::Value) -> bool {
    match method {
        "agent.start" => {
            params.get("wait_ready") == Some(&serde_json::Value::Bool(true))
                || matches!(params["driver"].as_str(), Some("acp" | "auto"))
        }
        "agent.task" => {
            params["new"].is_object()
                && matches!(
                    params["driver"]
                        .as_str()
                        .or_else(|| params["new"]["driver"].as_str()),
                    Some("acp" | "auto")
                )
        }
        "agent.delegate" => params
            .get("prompt")
            .is_some_and(serde_json::Value::is_string),
        "agent.cancel" => params.get("wait_ms").and_then(serde_json::Value::as_u64) != Some(0),
        _ => is_waiting(method),
    }
}

/// The most a reply to `method` with `params` may be waited for beyond the base reply deadline:
/// the explicit wait (clamped), or for a waiting method with no explicit wait the full
/// [`MAX_WAIT_MS`] (its default is smaller, and the service ends it first).
pub fn wait_budget_ms(method: &str, params: &serde_json::Value) -> u64 {
    let explicit = ["timeout_ms", "wait_ms"]
        .iter()
        .filter_map(|k| params.get(k).and_then(serde_json::Value::as_u64))
        .max();
    match explicit {
        Some(ms) => ms.min(MAX_WAIT_MS),
        None if is_waiting(method) => MAX_WAIT_MS,
        None => 0,
    }
}

/// Events returned by one `events.poll` (the batch also stops at [`EVENT_BATCH_BYTES`]).
pub const MAX_EVENTS_PER_POLL: usize = 128;

/// Raw bytes of one bulk chunk (base64 in the frame: about 43 KiB, inside a control frame).
pub const BULK_CHUNK_BYTES: usize = 32 * 1024;
/// Raw bytes of one `screen.image` chunk (base64 in the frame: about 1.4 MiB, inside a screen frame).
pub const IMAGE_CHUNK_BYTES: usize = 1024 * 1024;

/// How a frame is budgeted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameClass {
    Control,
    Metadata,
    Screen,
}

impl FrameClass {
    pub const fn limit(self) -> usize {
        match self {
            FrameClass::Control => CONTROL_FRAME_BYTES,
            FrameClass::Metadata => METADATA_FRAME_BYTES,
            FrameClass::Screen => SCREEN_FRAME_BYTES,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            FrameClass::Control => "control",
            FrameClass::Metadata => "metadata",
            FrameClass::Screen => "screen",
        }
    }
}

/// Methods whose reply is metadata (a listing, a layout, an event batch): bigger than a control
/// reply, still bounded.
const METADATA_METHODS: &[&str] = &[
    // Up to 32 waiting messages of 4096 bytes each.
    "agent.queue_messages",
    "workflow.get",
    "workflow.check",
    "workflow.import",
    "workflow.run",
    "workflow.resume",
    "workflow.runs",
    "run.get",
    "run.reply",
    "run.timeline",
    "run.scan",
    "run.changes",
    "run.export",
    "run.prune",
    "events.poll",
    "actions.list",
    "api.schema",
    "capability.list",
    "help",
    "layout.get",
    "session.list",
    "session.running",
    "keys.export",
    "config.print",
    "plugin.logs",
    "notify.log",
    "task.board",
    "agent.rollup",
    "agent.reply",
    "session.find",
    "session.command_results",
    "pane.multi_search",
    "skill.get",
    "fan.compare",
    "attribution.changes",
    "handoff.plan",
    "agent.manifest",
    "layout.template.export",
    "bridge.manifest",
    "request.items",
    "request.wait",
    "background.summary",
    "panel.state",
    "workspace.get",
    "handoff.verify",
    "pane.titles",
    "pane.timeline",
    "resource.sessions",
    "job.log",
    // A document of bounded sections (settings, origins, detections, connections), each cut at a
    // byte budget with a visible `truncated` marker; far above a control frame by design.
    "diagnostics.bundle",
    "app.diagnostics",
    "kube.contexts",
    "kube.pods",
    "connections.environments",
    // A dry run lists a row per alias, and a confirm names every alias it refused: both pass a
    // control frame on a large config, and a confirm may already have saved hosts. A very large
    // config can pass this class too; `compact` pages it.
    "host.import_ssh_config",
    "worktree.repositories",
];

/// A listing or search: every `*.list`, `*_list` (`agent.queue_list`) and `*.search` method returns a collection kept under a
/// count cap by its owner (a few hundred to 4096 entries), so it is a metadata reply.
fn is_listing(method: &str) -> bool {
    method.ends_with(".list") || method.ends_with("_list") || method.ends_with(".search")
}

/// Methods whose reply is screen or terminal content (each is clamped or paged by its action to
/// fit: see `docs/limits.md`).
const SCREEN_METHODS: &[&str] = &[
    "screen.sync",
    "screen.image",
    "session.screen",
    "session.copy_command",
    "session.read",
    "agent.read",
    "pane.capture",
    "files.preview",
    "job.output",
    "job.match",
    "background.detail",
    "attachment.get",
    "remote.read_file",
    "changes.get",
    "checkpoint.diff",
    "compat.read",
    "history.get",
    "pane.snapshot_at",
    "thread.get",
    "thread.transcript",
    "handoff.snapshot",
    "review.summary",
    "ship.preview",
    "agent.mail_read",
    "session.wait",
    "browser.snapshot",
    "browser.events",
    "browser.eval",
];

/// The reply class of `method`.
pub fn reply_class(method: &str) -> FrameClass {
    if SCREEN_METHODS.contains(&method) {
        FrameClass::Screen
    } else if METADATA_METHODS.contains(&method) || is_listing(method) {
        FrameClass::Metadata
    } else {
        FrameClass::Control
    }
}

/// Methods whose `text` is a user-input message.
pub const INPUT_METHODS: &[&str] = &["session.send_text", "session.type_text", "session.paste"];

/// True when `method`'s `text` parameter is over [`INPUT_MESSAGE_BYTES`]; nothing else is looked
/// at. The one check both boundaries (socket server and embedded runtime) apply.
pub fn input_too_large(method: &str, params: &serde_json::Value) -> Option<usize> {
    if !INPUT_METHODS.contains(&method) {
        return None;
    }
    let n = params.get("text")?.as_str()?.len();
    (n > INPUT_MESSAGE_BYTES).then_some(n)
}

/// The error for a user-input message of `n` bytes over [`INPUT_MESSAGE_BYTES`], the same at
/// every boundary.
pub fn input_refusal(method: &str, n: usize) -> crate::ErrorBody {
    crate::ErrorBody::new(
        "too_large",
        format!(
            "{method} text is {n} bytes; one message is at most {INPUT_MESSAGE_BYTES} (send larger input with bulk.transfer)"
        ),
    )
}

/// `text` cut into consecutive pieces of at most [`INPUT_MESSAGE_BYTES`], on character
/// boundaries: typing is a stream, so sending the pieces in order is the same as one send.
pub fn split_input(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = text;
    while !rest.is_empty() {
        let mut cut = rest.len().min(INPUT_MESSAGE_BYTES);
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    out
}

/// True when `body` nests deeper than `max` arrays/objects. Strings (and their escapes) are
/// skipped, so brackets inside text do not count. No allocation.
pub fn json_too_deep(body: &[u8], max: usize) -> bool {
    let (mut depth, mut in_str, mut escaped) = (0usize, false, false);
    for &b in body {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > max {
                    return true;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn depth_counts_containers_not_text() {
        let nest = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(!json_too_deep(
            nest(MAX_JSON_DEPTH).as_bytes(),
            MAX_JSON_DEPTH
        ));
        assert!(json_too_deep(
            nest(MAX_JSON_DEPTH + 1).as_bytes(),
            MAX_JSON_DEPTH
        ));
        let text = format!("\"{}\\\"{}\"", "[".repeat(500), "{".repeat(500));
        assert!(!json_too_deep(text.as_bytes(), 1));
    }

    #[test]
    fn classes_are_ordered_and_methods_map() {
        const { assert!(CONTROL_FRAME_BYTES < METADATA_FRAME_BYTES) };
        const { assert!(METADATA_FRAME_BYTES < SCREEN_FRAME_BYTES) };
        assert_eq!(MAX_FRAME_BYTES, FrameClass::Screen.limit());
        assert_eq!(reply_class("screen.sync"), FrameClass::Screen);
        assert_eq!(reply_class("events.poll"), FrameClass::Metadata);
        assert_eq!(reply_class("core.info"), FrameClass::Control);
        // A bulk chunk (base64: 4/3 growth plus the envelope) fits a control frame.
        const { assert!(BULK_CHUNK_BYTES.div_ceil(3) * 4 + 512 < CONTROL_FRAME_BYTES) };
        const { assert!(IMAGE_CHUNK_BYTES.div_ceil(3) * 4 + 512 < SCREEN_FRAME_BYTES) };
    }

    #[test]
    fn split_input_keeps_every_byte_in_order_within_the_limit() {
        let text = "\u{65e5}".repeat(INPUT_MESSAGE_BYTES); // 3 bytes each
        let parts = split_input(&text);
        assert!(
            parts
                .iter()
                .all(|p| p.len() <= INPUT_MESSAGE_BYTES && !p.is_empty())
        );
        assert_eq!(parts.concat(), text);
        assert!(parts.len() >= 3);
        assert!(split_input("").is_empty());
    }

    #[test]
    fn a_request_waits_by_its_method_and_the_wait_its_parameters_ask_for() {
        use serde_json::json;
        let none = json!({});
        assert!(request_waits("agent.wait", &none));
        assert!(request_waits("events.poll", &none));
        assert!(!request_waits("agent.list", &none));
        assert!(!request_waits("plugin.x.do", &none));
        assert!(request_waits("run.takeover", &none));
        assert!(request_waits("agent.close", &none));
        assert!(!request_waits("agent.start", &none));
        assert!(request_waits("agent.start", &json!({"driver":"acp"})));
        assert!(request_waits(
            "agent.task",
            &json!({"new":{"kind":"fixture"},"driver":"acp"})
        ));
        assert!(!request_waits("agent.task", &json!({"to":"fixture"})));
        assert!(!request_waits("agent.start", &json!({"wait_ready": false})));
        assert!(request_waits("agent.start", &json!({"wait_ready": true})));
        assert!(!request_waits("agent.delegate", &json!({"parent": "a"})));
        assert!(request_waits("agent.delegate", &json!({"prompt": "go"})));
        assert!(request_waits("agent.cancel", &none));
        assert!(request_waits("agent.cancel", &json!({"wait_ms": 1})));
        assert!(!request_waits("agent.cancel", &json!({"wait_ms": 0})));
    }

    #[test]
    fn input_limit_is_exact() {
        let at = json!({"text": "x".repeat(INPUT_MESSAGE_BYTES)});
        let over = json!({"text": "x".repeat(INPUT_MESSAGE_BYTES + 1)});
        assert_eq!(input_too_large("session.paste", &at), None);
        assert_eq!(
            input_too_large("session.paste", &over),
            Some(INPUT_MESSAGE_BYTES + 1)
        );
        assert_eq!(input_too_large("core.info", &over), None);
    }
}
