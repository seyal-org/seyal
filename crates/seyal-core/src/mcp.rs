//! MCP (stdio JSON-RPC) adapter. Tools are generated from the action registry, so every
//! capability agents can use here is the same one the CLI and terminal use (ADR-0002).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    api_schema::{action_name, tool_name},
    runtime::{ACTIONS, ActionSpec},
};
use crate::{schema, sync::LockExt};

const PROTOCOL: &str = "2025-06-18";

/// Longest request line (without its newline) the stdio adapter reads. A tool call becomes one
/// control request (at most 64 KiB), so a line past twice that cannot succeed; it is skipped
/// without being buffered.
pub const MAX_LINE_BYTES: usize = 2 * seyal_protocol::limits::CONTROL_FRAME_BYTES;
/// Longest reply line the adapter writes: a screen-class result (4 MiB) pretty-printed and
/// escaped into a text block. A reply past it becomes an error result.
pub const MAX_REPLY_LINE_BYTES: usize = 4 * seyal_protocol::limits::SCREEN_FRAME_BYTES;

/// One line of input.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    /// A complete line (or the last one, unterminated), at most the limit.
    Text(String),
    /// A line over the limit; `skipped` bytes were read and discarded up to its newline (or the end of
    /// input) without being held.
    TooLong { skipped: usize },
}

/// Reads the next line holding at most `max` bytes: nothing past `max` is ever buffered, so a
/// peer that never sends a newline, or sends one endless line, costs no memory. `Ok(None)` is the
/// end of input. Invalid UTF-8 is replaced, and fails the JSON parse later, instead of ending the
/// session.
pub fn read_line_bounded(
    input: &mut impl std::io::BufRead,
    max: usize,
) -> std::io::Result<Option<Line>> {
    let mut line: Vec<u8> = Vec::new();
    let (mut skipped, mut over, mut any) = (0usize, false, false);
    loop {
        let buf = match input.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if buf.is_empty() {
            break;
        }
        any = true;
        let (chunk, found) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (&buf[..i], Some(i + 1)),
            None => (buf, None),
        };
        if over {
            skipped += chunk.len();
        } else if line.len() + chunk.len() > max {
            over = true;
            skipped = line.len() + chunk.len();
            line = Vec::new();
        } else {
            line.extend_from_slice(chunk);
        }
        let used = found.unwrap_or(chunk.len());
        input.consume(used);
        if found.is_some() {
            break;
        }
    }
    if !any {
        return Ok(None);
    }
    if over {
        return Ok(Some(Line::TooLong { skipped }));
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(Line::Text(
        String::from_utf8_lossy(&line).into_owned(),
    )))
}

/// A reply over its limit is replaced by an error the agent can act on.
fn bounded_reply(msg: &Value, r: Value) -> Value {
    if r.to_string().len() > MAX_REPLY_LINE_BYTES {
        json!({"jsonrpc":"2.0","id":msg.get("id").cloned(),"error":{"code":-32603,
            "message": format!("the reply is over {MAX_REPLY_LINE_BYTES} bytes; ask for less")}})
    } else {
        r
    }
}

fn too_long(skipped: usize) -> Value {
    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,
        "message": format!("request line is {skipped} bytes; the limit is {MAX_LINE_BYTES}")}})
}

/// Serves JSON-RPC lines from `input` to `output` until the input ends. A line over
/// [`MAX_LINE_BYTES`] gets one error reply (id null) and the next line is read normally.
/// Requests are handled one at a time, in order; see [`serve_concurrent`] for the adapter.
pub fn serve_lines(
    input: &mut impl std::io::BufRead,
    output: &mut impl std::io::Write,
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> std::io::Result<()> {
    while let Some(line) = read_line_bounded(input, MAX_LINE_BYTES)? {
        let reply = match line {
            Line::TooLong { skipped } => Some(too_long(skipped)),
            Line::Text(text) => match serde_json::from_str::<Value>(&text) {
                Ok(msg) => handle(&msg, call).map(|r| bounded_reply(&msg, r)),
                Err(_) => None,
            },
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Maximum number of concurrent waits, each with a dedicated daemon connection.
pub const MAX_IN_FLIGHT: usize = 8;
/// Pending routine requests, in addition to the one being served.
const ROUTINE_QUEUE: usize = 8;

/// One daemon call: an action name and its parameters.
pub type CallFn = Box<dyn FnMut(&str, Value) -> Result<Value, String> + Send>;

/// Cancellation state for one wait and its dedicated daemon connection.
#[derive(Default)]
pub struct WaitCancellation(std::sync::Mutex<(bool, Option<std::os::unix::net::UnixStream>)>);

impl WaitCancellation {
    pub fn is_cancelled(&self) -> bool {
        self.0.locked().0
    }

    pub(crate) fn attach(&self, conn: std::os::unix::net::UnixStream) -> std::io::Result<()> {
        let mut state = self.0.locked();
        if state.0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "wait cancelled",
            ));
        }
        state.1 = Some(conn);
        Ok(())
    }

    fn cancel(&self) {
        let mut state = self.0.locked();
        state.0 = true;
        if let Some(conn) = state.1.take() {
            let _ = conn.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn is_wait(msg: &Value) -> bool {
    if msg["method"] != "tools/call" {
        return false;
    }
    let params = &msg["params"];
    let tool = params["name"].as_str().unwrap_or_default();
    let args = &params["arguments"];
    let (action, args) = match tool.strip_prefix("seyal_").unwrap_or(tool) {
        "call" => (args["action"].as_str(), &args["params"]),
        "run_command" => return args["wait"] != false,
        _ => (action_name(tool), args),
    };
    // The service's own rule (`limits::waits`), so a call is a wait on both sides or neither.
    action.is_some_and(|action| crate::limits::waits(action, args))
}

/// The action this tool call dispatches. A command creates a pane before waiting.
fn requested_action(msg: &Value) -> Option<&str> {
    if msg["method"] != "tools/call" {
        return None;
    }
    let params = &msg["params"];
    let tool = params["name"].as_str().unwrap_or_default();
    match tool.strip_prefix("seyal_").unwrap_or(tool) {
        "call" => params["arguments"]["action"].as_str(),
        "run_command" => Some("pane.new"),
        _ => action_name(tool),
    }
}

fn request_error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

/// Serves routine requests in input order on a dedicated connection. Long waits have
/// independent connections and can finish in any order. The reader handles cancellation,
/// initialization and pings directly and never waits for a worker slot.
pub fn serve_concurrent<W, F>(
    input: &mut impl std::io::BufRead,
    output: W,
    workers: usize,
    make_call: F,
) -> std::io::Result<()>
where
    W: std::io::Write + Send,
    F: Fn(Option<Arc<WaitCancellation>>) -> CallFn + Sync,
{
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc,
    };
    let max = workers.clamp(1, MAX_IN_FLIGHT);
    let out = Mutex::new((output, None::<std::io::Error>));
    let failed = AtomicBool::new(false);
    let waits = Mutex::new(Vec::<(Value, Arc<WaitCancellation>)>::new());
    // Routine requests finished so far, so a wait can follow a restriction asked before it.
    let handled = (Mutex::new(0u64), std::sync::Condvar::new());
    // Writes one reply line whole; the first write error is kept and stops the reader.
    let write_reply = |g: &mut (W, Option<std::io::Error>), reply: Value| {
        if g.1.is_some() {
            return;
        }
        let r = writeln!(g.0, "{reply}").and_then(|()| g.0.flush());
        if let Err(e) = r {
            g.1 = Some(e);
            failed.store(true, SeqCst);
        }
    };
    let send = |reply| write_reply(&mut out.lock().unwrap_or_else(|e| e.into_inner()), reply);
    std::thread::scope(|scope| -> std::io::Result<()> {
        let (tx, rx) = mpsc::sync_channel::<Value>(ROUTINE_QUEUE);
        scope.spawn(|| {
            let mut call = None;
            for msg in rx {
                let call = call.get_or_insert_with(|| make_call(None));
                if let Some(reply) = handle(&msg, &mut **call) {
                    send(bounded_reply(&msg, reply));
                }
                *handled.0.locked() += 1;
                handled.1.notify_all();
            }
        });
        let mut no_call = |_: &str, _: Value| -> Result<Value, String> {
            Err("this request does not use the daemon".into())
        };
        let (mut queued, mut narrowing_ticket) = (0u64, 0u64);
        let read_result = loop {
            if failed.load(SeqCst) {
                break Ok(());
            }
            let line = match read_line_bounded(input, MAX_LINE_BYTES) {
                Ok(Some(line)) => line,
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            };
            let text = match line {
                Line::TooLong { skipped } => {
                    send(too_long(skipped));
                    continue;
                }
                Line::Text(t) => t,
            };
            let Ok(msg) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            if method == "notifications/cancelled" && msg.get("id").is_none() {
                if let Some(id) = msg["params"].get("requestId")
                    && let Some((_, cancellation)) =
                        waits.locked().iter().find(|(active, _)| active == id)
                {
                    cancellation.cancel();
                }
                continue;
            }
            if msg.get("id").is_none() || matches!(method, "initialize" | "ping") {
                if let Some(r) = handle(&msg, &mut no_call) {
                    send(bounded_reply(&msg, r));
                }
                continue;
            }
            if !is_wait(&msg) {
                let narrowing =
                    matches!(requested_action(&msg), Some("core.restrict" | "core.auth"));
                match tx.try_send(msg) {
                    Ok(()) => {
                        queued += 1;
                        if narrowing {
                            narrowing_ticket = queued;
                        }
                    }
                    Err(mpsc::TrySendError::Full(msg)) => send(request_error(
                        &msg["id"],
                        -32000,
                        "routine request queue is full",
                    )),
                    Err(mpsc::TrySendError::Disconnected(_)) => {}
                }
                continue;
            }
            let mut active = waits.locked();
            let id = &msg["id"];
            let error = if active.iter().any(|(other, _)| other == id) {
                Some("a wait with this request id is already running")
            } else if active.len() >= max {
                Some("wait workers are busy; retry after a wait finishes")
            } else {
                None
            };
            if let Some(error) = error {
                drop(active);
                send(request_error(id, -32000, error));
                continue;
            }
            let cancellation = Arc::new(WaitCancellation::default());
            active.push((id.clone(), cancellation.clone()));
            drop(active);
            let (waits, out, write_reply, make_call) = (&waits, &out, &write_reply, &make_call);
            let (handled, after) = (&handled, narrowing_ticket);
            scope.spawn(move || {
                // A restriction or authentication requested before this wait must finish first.
                let mut done = handled.0.locked();
                while *done < after && !cancellation.is_cancelled() {
                    done = handled
                        .1
                        .wait_timeout(done, std::time::Duration::from_millis(50))
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                drop(done);
                let may_have_run = !cancellation.is_cancelled()
                    && requested_action(&msg)
                        .and_then(crate::policy::of_name)
                        .is_none_or(|policy| policy.effect != crate::policy::Effect::Observe);
                let reply = if cancellation.is_cancelled() {
                    None
                } else {
                    let mut call = make_call(Some(cancellation.clone()));
                    handle(&msg, &mut *call).map(|r| bounded_reply(&msg, r))
                };
                let mut output = out.lock().unwrap_or_else(|e| e.into_inner());
                let mut active = waits.locked();
                let cancelled = cancellation.is_cancelled();
                active.retain(|(id, _)| *id != msg["id"]);
                drop(active);
                if cancelled {
                    let error = if may_have_run {
                        request_error(&msg["id"], -32000,
                            "outcome_unknown: stopped waiting after the request may have run; check its effects before retrying")
                    } else {
                        request_error(&msg["id"], -32800, "wait cancelled")
                    };
                    write_reply(&mut output, error);
                } else if let Some(reply) = reply {
                    write_reply(&mut output, reply);
                }
            });
        };
        for (_, cancellation) in waits.locked().iter() {
            cancellation.cancel();
        }
        drop(tx);
        read_result
    })?;
    match out.into_inner().unwrap_or_else(|e| e.into_inner()).1 {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
pub(crate) fn input_schema_for_test(action: &'static ActionSpec) -> Value {
    input_schema(action)
}

fn input_schema(action: &'static ActionSpec) -> Value {
    let args = schema::parse(action.params);
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();

    for arg in args {
        // `any` is not a JSON Schema type: an untyped argument is the empty schema.
        let mut property = if arg.ty == schema::Ty::Any {
            json!({})
        } else {
            json!({"type": arg.ty.name()})
        };

        if !arg.choices.is_empty() {
            property["enum"] = json!(arg.choices);
        }

        if arg.required {
            required.push(arg.name.clone());
        }

        properties.insert(arg.name, property);
    }

    let mut schema = json!({
        "type": "object",
        "properties": properties,
    });

    if !required.is_empty() {
        schema["required"] = json!(required);
    }

    schema
}

/// Why the live action list could not be read.
struct ListError(String);

impl std::fmt::Display for ListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Application and plugin actions currently offered by the connected runtime, read a page at a
/// time so the reply never meets the listing limit. A failed read is an error the caller shows,
/// not an empty list.
fn live_actions(
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> Result<Vec<Value>, ListError> {
    const PAGE: usize = 150;
    let mut all: Vec<Value> = Vec::new();
    for page in 0..40 {
        let Value::Array(rows) = call(
            "actions.list",
            json!({"offset": page * PAGE, "limit": PAGE}),
        )
        .map_err(ListError)?
        else {
            return Err(ListError("actions.list did not return a list".into()));
        };
        let short = rows.len() < PAGE;
        all.extend(rows);
        if short {
            break;
        }
    }
    Ok(all
        .into_iter()
        .filter(|a| {
            a["name"]
                .as_str()
                .is_some_and(|n| action_name(&tool_name(n)).is_none())
        })
        .collect())
}

struct Profile {
    full: bool,
    allow: Vec<String>,
    deny: Vec<String>,
}

/// The tool profile: env `SEYAL_MCP_PROFILE` overrides the `mcp.profile` setting (default curated).
fn profile(call: &mut dyn FnMut(&str, Value) -> Result<Value, String>) -> Profile {
    let mut get = |key: &str| -> Option<String> {
        call("settings.get", json!({"key": key})).ok()?["value"]
            .as_str()
            .map(str::to_owned)
    };
    let list = |v: Option<String>| -> Vec<String> {
        v.unwrap_or_default()
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect()
    };
    let chosen = std::env::var("SEYAL_MCP_PROFILE")
        .ok()
        .or_else(|| get("mcp.profile"));
    Profile {
        full: chosen.as_deref() == Some("full"),
        allow: list(get("mcp.tools_allow")),
        deny: list(get("mcp.tools_deny")),
    }
}

/// Whether the grant (`core.info.caller`; absent: unknown, so no filtering) lets `action` be called.
fn action_permitted(grant: &Value, pane_spawn: bool, action: &str, scope: &str) -> bool {
    if !grant.is_object() {
        return true;
    }
    let scopes: Vec<&str> = grant["scopes"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // The runtime authorizes these calls against the pane's own tree. Listing a tool
    // does not validate a target or a specific call.
    let scope_ok = scopes.contains(&scope)
        || (scope == "task" && scopes.contains(&"control"))
        || (pane_spawn
            && !matches!(scope, "read" | "input")
            && crate::agents::spawn::decided_by_spawn(action));
    let listed = match grant["actions"].as_array() {
        Some(l) => l.iter().any(|a| a == action),
        None => true,
    };
    scope_ok && (listed || crate::access::OPEN.contains(&action))
}

/// Whether the tool named `tool` can be used under `grant`. A tool that is not a registry
/// action (a plugin or application action) is judged by its listed scope, and stays when unknown.
fn tool_permitted(grant: &Value, pane_spawn: bool, tool: &str) -> bool {
    let curated = crate::mcp_tools::used_actions(tool);
    let actions: Vec<&'static str> = if curated.is_empty() {
        action_name(tool).into_iter().collect()
    } else {
        curated
    };
    actions.iter().all(|a| {
        ACTIONS
            .iter()
            .find(|s| s.name == *a)
            .is_none_or(|s| action_permitted(grant, pane_spawn, a, s.scope))
    })
}

/// Whether any action behind the tool `tool` belongs to a pack in `off`.
fn tool_in_off_pack(tool: &str, off: &[String]) -> bool {
    let curated = crate::mcp_tools::used_actions(tool);
    let actions: Vec<&str> = if curated.is_empty() {
        action_name(tool).into_iter().collect()
    } else {
        curated
    };
    actions.iter().any(|a| {
        matches!(crate::packs::owner_of(a), Some(crate::packs::Owner::Pack(id)) if off.iter().any(|o| o == id))
    })
}

/// Handles one JSON-RPC message; `call` runs an action. Returns None for notifications.
pub fn handle(
    msg: &Value,
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method")?.as_str()?;
    let reply = |result: Value| {
        id.clone()
            .map(|id| json!({"jsonrpc":"2.0","id":id,"result":result}))
    };
    let fail = |code: i64, m: String| {
        id.clone()
            .map(|id| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":m}}))
    };
    match method {
        "initialize" => reply(
            json!({"protocolVersion": PROTOCOL, "capabilities": {"tools": {}},
            "instructions": crate::integrations::INSTRUCTIONS, "serverInfo": {"name": "seyal", "version": env!("CARGO_PKG_VERSION")}}),
        ),
        "ping" => reply(json!({})),
        "tools/list" => {
            let profile = profile(call);
            let mut tools = crate::mcp_tools::curated_list(profile.full);
            let hide_presets = crate::access::ambient().is_some_and(|caller| caller.restricted())
                && call("agent.presets", json!({})).is_err();
            if hide_presets {
                tools.retain(|tool| tool["name"] != "seyal_agent_presets");
            }
            if profile.full {
                // Every other action, under its generated name; curated definitions win.
                let curated: std::collections::HashSet<String> = tools
                    .iter()
                    .filter_map(|t| t["name"].as_str().map(str::to_owned))
                    .collect();
                tools.extend(
                    ACTIONS
                        .iter()
                        .filter(|a| {
                            !curated.contains(&tool_name(a.name))
                                && !(hide_presets && a.name == "agent.presets")
                        })
                        .map(|a| {
                            json!({
                                "name": tool_name(a.name),
                                "description": format!("{}. {}", a.description, a.name),
                                "inputSchema": input_schema(a),
                            })
                        }),
                );
                let live = live_actions(call).unwrap_or_else(|e| {
                    eprintln!("seyal-mcp: the live action list could not be read: {e}");
                    Vec::new()
                });
                tools.extend(live.iter().filter_map(|a| {
                    let n = a["name"].as_str()?;
                    let d = a["description"].as_str().unwrap_or_default();
                    let suffix = if a["plugin"].is_string() {
                        " (plugin)"
                    } else {
                        ""
                    };
                    Some(json!({
                        "name": tool_name(n),
                        "description": format!("{d}{suffix}"),
                        "inputSchema": {"type": "object", "additionalProperties": true},
                    }))
                }));
            } else {
                // Extra single actions the user opted into (settings `mcp.tools_allow`).
                for a in ACTIONS.iter().filter(|a| {
                    profile
                        .allow
                        .iter()
                        .any(|n| n == a.name || tool_name(a.name) == *n)
                }) {
                    let name = tool_name(a.name);
                    if !tools.iter().any(|t| t["name"] == name) {
                        tools.push(json!({"name": name, "description": format!("{}. {}", a.description, a.name), "inputSchema": input_schema(a)}));
                    }
                }
            }
            tools.retain(|t| !profile.deny.iter().any(|n| t["name"] == *n));
            // Expose only what this connection's grant can call (F09). The gate still decides
            // every call; this keeps the list honest.
            if let Ok(info) = call("core.info", json!({})) {
                let grant = &info["caller"];
                let pane_spawn = serde_json::from_value::<crate::access::Caller>(grant.clone())
                    .is_ok_and(|caller| crate::access::spawn_source(&caller).is_some());
                tools.retain(|t| {
                    tool_permitted(grant, pane_spawn, t["name"].as_str().unwrap_or_default())
                });
            } else {
                tools.retain(|t| t["name"] != "seyal_remote_open_session");
            }
            // A pack that is off offers no tools (a direct call still answers `disabled`). An
            // older service without `packs.list` hides nothing.
            if let Ok(list) = call("packs.list", json!({})) {
                let off = crate::packs::off_ids(&list);
                if !off.is_empty() {
                    tools.retain(|t| {
                        !tool_in_off_pack(t["name"].as_str().unwrap_or_default(), &off)
                    });
                }
            }
            reply(json!({"tools": tools}))
        }
        "tools/call" => {
            let p = msg.get("params")?;
            let tool = p.get("name").and_then(|n| n.as_str())?;
            let args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let tool_full = format!("seyal_{}", tool.strip_prefix("seyal_").unwrap_or(tool));
            if let Some(result) = crate::mcp_tools::call_curated(&tool_full, args.clone(), call) {
                return match result {
                    Ok(v) => reply(
                        json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}], "isError": false}),
                    ),
                    Err(e) => {
                        reply(json!({"content": [{"type": "text", "text": e}], "isError": true}))
                    }
                };
            }
            let dynamic;
            let action = match action_name(tool) {
                Some(a) => a,
                None => {
                    let full = format!("seyal_{}", tool.strip_prefix("seyal_").unwrap_or(tool));
                    let live = match live_actions(call) {
                        Ok(live) => live,
                        Err(e) => {
                            return reply(json!({"content": [{"type": "text",
                                "text": format!("the action list could not be read: {e}")}],
                                "isError": true}));
                        }
                    };
                    dynamic = live
                        .into_iter()
                        .filter_map(|a| a["name"].as_str().map(str::to_owned))
                        .find(|n| tool_name(n) == full);
                    match dynamic.as_deref() {
                        Some(a) => a,
                        None => return fail(-32602, "unknown tool".into()),
                    }
                }
            };
            match call(action, args) {
                Ok(v) => reply(
                    json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}], "isError": false}),
                ),
                // Action failures are tool results, not protocol errors, so the agent can react.
                Err(e) => reply(json!({"content": [{"type": "text", "text": e}], "isError": true})),
            }
        }
        "resources/list" => reply(json!({"resources": []})),
        "prompts/list" => reply(json!({"prompts": []})),
        "shutdown" => reply(json!({})),
        m if m.starts_with("notifications/") => None,
        other => fail(-32601, format!("method not found: {other}")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_live_list_is_read_in_pages_and_a_failure_is_an_error_not_an_empty_list() {
        let mut pages = vec![];
        let mut call = |_a: &str, p: Value| -> Result<Value, String> {
            let (o, l) = (p["offset"].as_u64().unwrap(), p["limit"].as_u64().unwrap());
            pages.push(o);
            let n = if o == 0 { l } else { 3 };
            Ok(json!(
                (0..n)
                    .map(|i| json!({"name": format!("plugin.x.a{o}_{i}"), "description": "d"}))
                    .collect::<Vec<_>>()
            ))
        };
        let all = live_actions(&mut call).ok().unwrap();
        assert_eq!(all.len(), 153);
        assert_eq!(pages, [0, 150]);
        let mut broken =
            |_a: &str, _p: Value| -> Result<Value, String> { Err("too_large: reply".into()) };
        assert!(live_actions(&mut broken).is_err());
    }

    use super::*;

    #[test]
    fn lists_every_action_and_routes_calls() {
        let mut seen = vec![];
        let mut call = |a: &str, p: Value| -> Result<Value, String> {
            if !["actions.list", "settings.get", "core.info"].contains(&a) {
                seen.push((a.to_string(), p.clone()));
            }
            if a == "actions.list" {
                Ok(json!([]))
            } else if a == "settings.get" {
                Ok(json!({"value": "full"}))
            } else if a == "session.close" {
                Err("not_found: no session x".into())
            } else {
                Ok(json!({"ok": true}))
            }
        };
        let l = handle(
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            &mut call,
        )
        .unwrap();
        assert_eq!(
            l["result"]["tools"].as_array().unwrap().len(),
            // every action, plus the curated-only tools (`seyal_run_command`, `seyal_call`)
            ACTIONS.len() + 2
        );
        assert!(
            l["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "seyal_agent_handover_preview")
        );
        let r = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"agent_list","arguments":{}}}), &mut call).unwrap();
        assert_eq!(r["result"]["isError"], false);
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"session_close","arguments":{"session":"x"}}}), &mut call).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle(
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"nope"}}),
            &mut call,
        )
        .unwrap();
        assert!(r["error"].is_object());
        assert!(
            handle(
                &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                &mut call
            )
            .is_none()
        );
        // `tools/list` also asks `packs.list` (to hide a switched-off pack's tools); the two
        // calls under test are the others.
        assert_eq!(seen.iter().filter(|(a, _)| a != "packs.list").count(), 2);
    }
}

#[cfg(test)]
mod former_row_tests {
    use super::*;

    /// The palette's standalone host rows are gone; their typed actions stay for MCP (by name
    /// with the full profile, through `seyal_call` otherwise) and for the CLI, which runs what
    /// `actions.list` holds.
    #[test]
    fn the_typed_actions_behind_the_former_palette_rows_stay_listed() {
        const FORMER: [(&str, &str); 7] = [
            ("host.add", "host"),
            ("host.connect", "host_id"),
            ("host.disconnect", "host_id"),
            ("host.edit", "host_id"),
            ("host.remove", "host_id"),
            ("forward.open", "host_id"),
            ("forward.close", "forward_id"),
        ];
        let mut call = |a: &str, _p: Value| -> Result<Value, String> {
            match a {
                "settings.get" => Ok(json!({"value": "full"})),
                "actions.list" => Ok(json!([])),
                _ => Ok(json!({})),
            }
        };
        let listed = handle(
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            &mut call,
        )
        .unwrap();
        let tools = listed["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "seyal_call"));
        let runtime = crate::runtime::Runtime::new();
        let cli = runtime.call("actions.list", json!({})).unwrap();
        let cli = cli.as_array().unwrap();
        for (action, takes) in FORMER {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name(action))
                .unwrap_or_else(|| panic!("MCP does not list {action}"));
            assert!(
                tool["inputSchema"]["properties"].get(takes).is_some(),
                "{action}: {tool}"
            );
            let row = cli.iter().find(|r| r["name"] == action);
            let row = row.unwrap_or_else(|| panic!("the CLI does not list {action}"));
            assert!(
                row["params"].as_str().is_some_and(|p| p.contains(takes)),
                "{action}: {row}"
            );
        }
    }
}

#[cfg(test)]
mod plugin_tests {
    use super::*;

    #[test]
    fn active_plugin_actions_are_tools_and_route_to_their_qualified_id() {
        let mut seen: Vec<String> = vec![];
        let mut call = |a: &str, _p: Value| -> Result<Value, String> {
            if a == "actions.list" {
                return Ok(json!([
                    {"name": "plugin.my-tool.do_it", "description": "does it", "scope": "read", "params": "{...}", "plugin": "my-tool"},
                    {"name": "session.list", "description": "x", "scope": "read", "params": "{}"},
                    {"name": "plugin.list", "description": "shadow", "scope": "read", "params": "{}", "plugin": "x"}
                ]));
            }
            if a == "settings.get" {
                return Ok(json!({"value": "full"}));
            }
            if a == "core.info" {
                return Ok(json!({}));
            }
            seen.push(a.to_string());
            Ok(json!({"ok": true}))
        };
        let l = handle(
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            &mut call,
        )
        .unwrap();
        let tools = l["result"]["tools"].as_array().unwrap();
        assert_eq!(
            tools.len(),
            ACTIONS.len() + 3,
            "one plugin tool, no shadowing"
        );
        assert!(
            tools
                .iter()
                .any(|t| t["name"] == "seyal_plugin_my-tool_do_it")
        );
        let r = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"plugin_my-tool_do_it","arguments":{"a":1}}}), &mut call).unwrap();
        assert_eq!(r["result"]["isError"], false);
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"plugin_gone_x"}}), &mut call).unwrap();
        assert!(r["error"].is_object());
        // `tools/list` asks `packs.list` to hide the tools of a switched-off pack; the only other
        // call is the plugin tool itself.
        assert_eq!(seen, ["packs.list", "plugin.my-tool.do_it"]);
    }
}

#[cfg(test)]
mod worker_guide_tests {
    use super::*;

    #[test]
    fn pane_token_sees_guide_schema_but_not_denied_presets_in_curated_or_full_lists() {
        for profile in ["curated", "full"] {
            let caller = crate::access::Caller {
                sessions: Some(vec!["s1".into()]),
                panes: Some(vec!["p1".into()]),
                ..crate::access::Caller::full()
            };
            let mut call = |action: &str, _params: Value| -> Result<Value, String> {
                match action {
                    "settings.get" => Ok(json!({"value": profile})),
                    "actions.list" | "packs.list" => Ok(json!([])),
                    "agent.presets" => Err("denied: owner-only".into()),
                    _ => Ok(json!({})),
                }
            };
            let response = crate::access::with_caller(Some(caller), || {
                handle(
                    &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
                    &mut call,
                )
                .unwrap()
            });
            let tools = response["result"]["tools"].as_array().unwrap();
            let guide = tools
                .iter()
                .find(|tool| tool["name"] == "seyal_agent_guide");
            assert!(guide.is_some(), "{profile} list hid agent.guide");
            assert!(
                !tools
                    .iter()
                    .any(|tool| tool["name"] == "seyal_agent_presets"),
                "{profile} list exposed denied agent.presets"
            );
            assert_eq!(
                guide.unwrap()["inputSchema"]["properties"]["workers"]["type"],
                "boolean"
            );
        }
    }
}

#[cfg(test)]
mod instructions_tests {
    use super::*;

    #[test]
    fn initialize_guides_agents_to_the_local_cli_with_scoped_mcp_fallback() {
        let mut call = |_: &str, _: Value| -> Result<Value, String> { Ok(json!({})) };
        let r = handle(
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
            &mut call,
        )
        .unwrap();
        let i = r["result"]["instructions"].as_str().unwrap();
        assert!(
            i.contains("Use the Seyal CLI or Seyal MCP tools")
                && i.contains("even when another terminal multiplexer is available")
                && i.contains("prefer the local shell and the CLI supplied by the pane")
                && i.contains("error.mcp_fallback: true")
                && i.contains("Keep that refusal in effect across routes")
                && i.contains(
                    "use seyal_agent_start to launch a registered agent with placement=split"
                )
                && i.contains("seyal_pane_new"),
            "{i}"
        );
    }
}
