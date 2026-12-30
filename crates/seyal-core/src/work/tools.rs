//! Declared tools (WORK-009/010): a person registers a program (CLI) or an MCP stdio server
//! once; agents and scripts then call it by name with validated parameters.
//!
//! The argv is fixed at registration. A call only fills declared placeholders, each value is
//! validated (length, choices, pattern, no leading `-` unless allowed, no control bytes) and
//! passed as one argv entry; there is never a shell. The child gets a minimal environment
//! (`PATH`, `LANG` and the names the tool declares), no stdin, bounded output and a hard
//! timeout. stdout is parsed as JSON only when the tool declares `output:"json"`; raw text is
//! always returned too. An MCP tool is discovered (`tool.discover`), and only the MCP tools
//! named in `allow` can be called; arguments are checked against the server's own schema first.
//! A tool with `effect:"write"` needs the `control` scope on every call and leaves a receipt.

use crate::sync::LockExt;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Stdio},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::runtime::str_arg;
use crate::{
    access,
    runtime::{ActionSpec, CallResult, Runtime, err},
};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "tool.register",
        description: "Declare a tool: kind cli (fixed argv with {param} placeholders) or mcp (stdio server argv plus the allowed tool names). Params are validated on every call; output json is parsed only when declared; effect write needs control scope per call",
        scope: "approve",
        params: "{name, kind:cli|mcp, argv:[string], params?:[{name, required?, max_len?, choices?, pattern?, allow_dash?}], output?:text|json, timeout_ms?, effect?:read|write, env?:[string], allow?:[string]}",
    },
    ActionSpec {
        name: "tool.list",
        description: "Declared tools with their params, effect and last discovery",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "tool.remove",
        description: "Forget a declared tool",
        scope: "approve",
        params: "{name}",
    },
    ActionSpec {
        name: "tool.discover",
        description: "Ask an MCP server what it offers: negotiated protocol, server info, tools (marking which are allowed). Bounded by the tool's timeout",
        scope: "task",
        params: "{name}",
    },
    ActionSpec {
        name: "tool.call",
        description: "Call a declared tool. cli: args fill the declared params; mcp: tool names an allowed server tool and args are checked against its schema. Returns exit/timeout, bounded stdout and stderr, and parsed json when declared",
        scope: "task",
        params: "{name, args?, tool?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const MAX_TOOLS: usize = 64;
const MAX_ARGV: usize = 32;
const MAX_PARAMS: usize = 16;
const MAX_VALUE: usize = 4096;
const OUT_CAP: usize = 256 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MAX_TIMEOUT_MS: u64 = 10 * 60 * 1000;
const MCP_PROTOCOL: &str = "2025-06-18";

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Data {
    #[serde(default)]
    pub tools: BTreeMap<String, Tool>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Tool {
    pub kind: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub params: Vec<Param>,
    pub output: String,
    pub timeout_ms: u64,
    pub effect: String,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub discovered: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Param {
    pub name: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub max_len: Option<usize>,
    #[serde(default)]
    pub choices: Option<Vec<String>>,
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub allow_dash: bool,
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| match m {
        "tool.register" => register(rt, &p),
        "tool.list" => Ok(list(rt)),
        "tool.remove" => {
            let n = str_arg(&p, "name")?;
            let removed = rt.automation_file().edit()?.tools.tools.remove(n).is_some();
            if !removed {
                return Err(err("not_found", format!("no tool {n}")));
            }
            rt.automation_file().commit()?;
            Ok(json!({"removed": n}))
        }
        "tool.discover" => discover(rt, &p),
        _ => call_tool(rt, &p),
    })
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

/// The absolute path of a program: as given if absolute, else the first match on PATH.
fn resolve_program(p: &str) -> Option<String> {
    let path = std::path::Path::new(p);
    if path.is_absolute() {
        return path.is_file().then(|| p.to_string());
    }
    if p.contains('/') {
        return None;
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(p))
        .find(|c| c.is_file())
        .map(|c| c.display().to_string())
}

fn register(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let name = str_arg(p, "name")?;
    if !valid_name(name) {
        return Err(err(
            "invalid_params",
            "name: 1-64 of letters, digits, _ - .",
        ));
    }
    let kind = str_arg(p, "kind")?;
    if kind != "cli" && kind != "mcp" {
        return Err(err("invalid_params", "kind is cli or mcp"));
    }
    let mut argv: Vec<String> = serde_json::from_value(p["argv"].clone())
        .map_err(|_| err("invalid_params", "argv:[string] is required"))?;
    if argv.is_empty()
        || argv.len() > MAX_ARGV
        || argv.iter().any(|a| a.contains('\0') || a.len() > MAX_VALUE)
    {
        return Err(err("invalid_params", "argv: 1-32 entries without NUL"));
    }
    argv[0] = resolve_program(&argv[0]).ok_or_else(|| {
        err(
            "not_found",
            "the program was not found (absolute path or a name on PATH)",
        )
    })?;
    let params: Vec<Param> = if p["params"].is_null() {
        vec![]
    } else {
        serde_json::from_value(p["params"].clone())
            .map_err(|e| err("invalid_params", format!("params: {e}")))?
    };
    if params.len() > MAX_PARAMS {
        return Err(err("invalid_params", "at most 16 params"));
    }
    for q in &params {
        if !valid_name(&q.name) {
            return Err(err("invalid_params", "param names: letters, digits, _ - ."));
        }
        if let Some(pat) = &q.pattern {
            Regex::new(pat).map_err(|e| err("invalid_params", format!("pattern: {e}")))?;
        }
    }
    // Every placeholder must name a declared param; a declared param must be used.
    let mut used = std::collections::HashSet::new();
    for a in &argv[1..] {
        let mut rest = a.as_str();
        while let Some(i) = rest.find('{') {
            let Some(j) = rest[i..].find('}') else {
                return Err(err("invalid_params", "unbalanced { in argv"));
            };
            let n = &rest[i + 1..i + j];
            if !params.iter().any(|q| q.name == n) {
                return Err(err(
                    "invalid_params",
                    format!("placeholder {{{n}}} is not a declared param"),
                ));
            }
            used.insert(n.to_string());
            rest = &rest[i + j + 1..];
        }
    }
    if kind == "cli" {
        if let Some(q) = params.iter().find(|q| !used.contains(&q.name)) {
            return Err(err(
                "invalid_params",
                format!("param {} is never used in argv", q.name),
            ));
        }
    } else if !params.is_empty() {
        return Err(err(
            "invalid_params",
            "an mcp tool declares allow, not params",
        ));
    }
    let output = p["output"].as_str().unwrap_or("text");
    if output != "text" && output != "json" {
        return Err(err("invalid_params", "output is text or json"));
    }
    let effect = p["effect"].as_str().unwrap_or("write");
    if effect != "read" && effect != "write" {
        return Err(err("invalid_params", "effect is read or write"));
    }
    let allow: Vec<String> = if p["allow"].is_null() {
        vec![]
    } else {
        serde_json::from_value(p["allow"].clone())
            .map_err(|_| err("invalid_params", "allow:[string]"))?
    };
    if kind == "mcp" && allow.is_empty() {
        return Err(err(
            "invalid_params",
            "an mcp tool needs allow:[tool names]",
        ));
    }
    if kind == "cli" && !allow.is_empty() {
        return Err(err("invalid_params", "allow applies to mcp tools"));
    }
    let env: Vec<String> = if p["env"].is_null() {
        vec![]
    } else {
        serde_json::from_value(p["env"].clone())
            .map_err(|_| err("invalid_params", "env:[string]"))?
    };
    if env
        .iter()
        .any(|e| e.is_empty() || !e.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    {
        return Err(err("invalid_params", "env holds variable names only"));
    }
    let tool = Tool {
        kind: kind.into(),
        argv,
        params,
        output: output.into(),
        timeout_ms: p["timeout_ms"]
            .as_u64()
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(100, MAX_TIMEOUT_MS),
        effect: effect.into(),
        env,
        allow,
        discovered: None,
    };
    {
        let mut g = rt.automation_file().edit()?;
        if !g.tools.tools.contains_key(name) && g.tools.tools.len() >= MAX_TOOLS {
            return Err(err("busy", "too many tools; remove some"));
        }
        g.tools.tools.insert(name.into(), tool);
    }
    rt.automation_file().commit()?;
    Ok(view(
        name,
        &rt.automation_file().d.locked().tools.tools[name],
    ))
}

fn view(name: &str, t: &Tool) -> Value {
    json!({"name": name, "kind": t.kind, "program": t.argv[0], "argv": t.argv, "params": t.params, "output": t.output,
        "timeout_ms": t.timeout_ms, "effect": t.effect, "env": t.env, "allow": t.allow, "discovered": t.discovered})
}

fn list(rt: &Arc<Runtime>) -> Value {
    let g = rt.automation_file().d.locked();
    json!(
        g.tools
            .tools
            .iter()
            .map(|(n, t)| view(n, t))
            .collect::<Vec<_>>()
    )
}

fn get(rt: &Arc<Runtime>, name: &str) -> Result<Tool, crate::proto::ErrorBody> {
    rt.automation_file()
        .d
        .locked()
        .tools
        .tools
        .get(name)
        .cloned()
        .ok_or_else(|| err("not_found", format!("no tool {name}")))
}

fn check_value(q: &Param, v: &str) -> Result<(), crate::proto::ErrorBody> {
    let bad = |m: &str| err("invalid_params", format!("{}: {m}", q.name));
    if v.len() > q.max_len.unwrap_or(MAX_VALUE).min(MAX_VALUE) {
        return Err(bad("too long"));
    }
    if v.chars()
        .any(|c| c == '\0' || (c.is_control() && c != '\t' && c != '\n'))
    {
        return Err(bad("control characters are not allowed"));
    }
    if v.starts_with('-') && !q.allow_dash {
        return Err(bad("a value starting with - could be read as an option"));
    }
    if q.choices
        .as_ref()
        .is_some_and(|c| !c.iter().any(|x| x == v))
    {
        return Err(bad("not one of the allowed choices"));
    }
    if let Some(pat) = &q.pattern {
        let re = Regex::new(&format!("^(?:{pat})$")).map_err(|_| bad("bad pattern"))?;
        if !re.is_match(v) {
            return Err(bad("does not match the declared pattern"));
        }
    }
    Ok(())
}

/// Fills `{param}` placeholders; every value was validated first.
fn build_argv(t: &Tool, args: &Value) -> Result<Vec<String>, crate::proto::ErrorBody> {
    let obj = args.as_object().cloned().unwrap_or_default();
    for k in obj.keys() {
        if !t.params.iter().any(|q| &q.name == k) {
            return Err(err("invalid_params", format!("unknown arg {k}")));
        }
    }
    let mut vals = BTreeMap::new();
    for q in &t.params {
        match obj.get(&q.name) {
            None | Some(Value::Null) if q.required => {
                return Err(err("invalid_params", format!("{} is required", q.name)));
            }
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => {
                check_value(q, s)?;
                vals.insert(q.name.clone(), s.clone());
            }
            Some(_) => {
                return Err(err(
                    "invalid_params",
                    format!("{} must be a string", q.name),
                ));
            }
        }
    }
    let mut out = vec![t.argv[0].clone()];
    for a in &t.argv[1..] {
        // One pass over the template: a substituted value is never scanned again, so a value
        // that holds `{other}` stays literal text and skips no check (UIX-06).
        let (mut s, mut skip, mut rest) = (String::new(), false, a.as_str());
        while let Some(open) = rest.find('{') {
            s.push_str(&rest[..open]);
            let tail = &rest[open..];
            let hit = t.params.iter().find(|q| {
                tail.strip_prefix('{')
                    .and_then(|x| x.strip_prefix(q.name.as_str()))
                    .is_some_and(|x| x.starts_with('}'))
            });
            match hit {
                Some(q) => {
                    match vals.get(&q.name) {
                        Some(v) => s.push_str(v),
                        None => skip = true, // an optional param left out drops its whole argument
                    }
                    rest = &tail[q.name.len() + 2..];
                }
                None => {
                    s.push('{');
                    rest = &tail[1..];
                }
            }
        }
        s.push_str(rest);
        if !skip {
            out.push(s);
        }
    }
    Ok(out)
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
    elapsed_ms: u64,
}

fn spawn(t: &Tool, argv: &[String], piped_stdin: bool) -> Result<Child, crate::proto::ErrorBody> {
    crate::lockrank::assert_none_held("a declared tool's process");
    let mut c = crate::childenv::command(&argv[0]);
    c.args(&argv[1..])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .stdin(if piped_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for n in &t.env {
        // Never hand a child the daemon's own credentials, even if a tool names them.
        if crate::childenv::is_credential_var(std::ffi::OsStr::new(n))
            || crate::childenv::is_socket_var(std::ffi::OsStr::new(n))
        {
            continue;
        }
        if let Some(v) = std::env::var_os(n) {
            c.env(n, v);
        }
    }
    // Own process group, so a timeout can end the whole tree (a shell wrapper's children too).
    crate::childenv::own_group(&mut c);
    c.spawn()
        .map_err(|e| err("spawn_failed", format!("{}: {e}", argv[0])))
}

fn run_cli(t: &Tool, argv: &[String]) -> Result<Ran, crate::proto::ErrorBody> {
    let started = Instant::now();
    let mut child = spawn(t, argv, false)?;
    let (o, e) = (
        crate::childenv::Capture::spawn(child.stdout.take(), OUT_CAP),
        crate::childenv::Capture::spawn(child.stderr.take(), OUT_CAP),
    );
    let end = started + Duration::from_millis(t.timeout_ms);
    let (mut code, mut timed_out) = (None, false);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                code = s.code();
                break;
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
            Ok(None) => {
                timed_out = true;
                crate::childenv::kill_group(&mut child);
                break;
            }
        }
    }
    let (o, e) = crate::childenv::collect(o, e);
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    Ok(Ran {
        code,
        stdout: text(o),
        stderr: text(e),
        timed_out,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn clean_text(s: &str, max: usize) -> String {
    clip(
        &s.chars()
            .map(|c| {
                if c.is_control() && c != '\n' && c != '\t' {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>(),
        max,
    )
}

/// Names under which a service hands out the place to continue a listing. Callers need them to
/// page; their text is still scrubbed for credential shapes and configured patterns.
const PAGE_CURSORS: &[&str] = &[
    "next_page_token",
    "page_token",
    "prev_page_token",
    "previous_page_token",
    "next_token",
    "continuation_token",
    "next_continuation_token",
    "pagination_token",
];

/// Words that say a `token` name holds a quantity or a time, not a token.
const QUANTITY_WORDS: &[&str] = &[
    "tokens",
    "count",
    "max",
    "min",
    "limit",
    "total",
    "used",
    "remaining",
    "num",
    "number",
    "budget",
    "expires",
    "expiry",
    "ttl",
];

/// The words of a key: split at punctuation and at camel-case boundaries, lower case.
fn key_words(key: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut chars = key.chars().peekable();
    let mut lower_before = false;
    while let Some(c) = chars.next() {
        if !c.is_alphanumeric() {
            words.push(String::new());
            lower_before = false;
            continue;
        }
        let next_lower = chars.peek().is_some_and(|n| n.is_lowercase());
        let upper_run_ends = next_lower
            && words
                .last()
                .and_then(|w| w.chars().last())
                .is_some_and(char::is_alphabetic);
        if c.is_uppercase() && (lower_before || upper_run_ends) {
            words.push(String::new());
        }
        lower_before = c.is_lowercase() || c.is_numeric();
        if let Some(w) = words.last_mut() {
            w.extend(c.to_lowercase());
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

fn only_figures(v: &Value) -> bool {
    match v {
        Value::String(_) => false,
        Value::Array(a) => a.iter().all(only_figures),
        Value::Object(m) => m.values().all(only_figures),
        _ => true,
    }
}

/// Whether the whole value under `key` must be hidden. Any secret-looking name is, except the
/// few that are plainly ordinary data.
fn hidden_under(key: &str, v: &Value) -> bool {
    if v.is_null() || v.is_boolean() {
        return false;
    }
    // "secretary" is not a secret.
    let name = key.to_ascii_lowercase().replace("secretar", "");
    if !crate::redact::is_secret_key(&name) {
        return false;
    }
    // Secret for more than the word `token`: hidden.
    if crate::redact::is_secret_key(&name.replace("token", "")) {
        return true;
    }
    let words = key_words(key);
    if PAGE_CURSORS.contains(&words.join("_").as_str()) {
        return false;
    }
    let quantity = words.iter().any(|w| QUANTITY_WORDS.contains(&w.as_str()));
    !(quantity && only_figures(v))
}

/// A tool's parsed result with secrets hidden and everything else, JSON types included, as it
/// was: every string is scrubbed, and a value under a secret's name is replaced.
fn scrub_result(v: &Value, literals: &[String]) -> Value {
    match v {
        Value::String(s) => Value::String(crate::redact::scrub(s, literals)),
        Value::Array(a) => Value::Array(a.iter().map(|x| scrub_result(x, literals)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| {
                    let x = if hidden_under(k, x) {
                        Value::String("[redacted]".into())
                    } else {
                        scrub_result(x, literals)
                    };
                    (crate::redact::scrub(k, literals), x)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The `stdout` and `parsed` a caller gets back. When something in the parsed value had to be
/// hidden, the raw text holds it too, so the scrubbed value is returned as the text.
fn scrubbed_output(
    text: &str,
    parsed: Option<&Value>,
    literals: &[String],
) -> (String, Option<Value>) {
    let shown = parsed.map(|v| scrub_result(v, literals));
    let stdout = match (&shown, parsed) {
        (Some(s), Some(raw)) if s != raw => clean_text(&s.to_string(), OUT_CAP),
        _ => crate::redact::scrub(&clean_text(text, OUT_CAP), literals),
    };
    (stdout, shown)
}

fn call_tool(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let name = str_arg(p, "name")?;
    let t = get(rt, name)?;
    if t.effect == "write" && !access::current().has("control") {
        return Err(err(
            "denied",
            format!("{name} changes state: calling it needs the control scope"),
        ));
    }
    let args = if p["args"].is_null() {
        json!({})
    } else {
        p["args"].clone()
    };
    let literals = rt.redactions();
    let scrub = |s: &str| crate::redact::scrub(&clean_text(s, OUT_CAP), &literals);
    let target = if t.kind == "mcp" {
        format!("{name}/{}", p["tool"].as_str().unwrap_or("?"))
    } else {
        name.to_string()
    };
    let receipt = (t.effect == "write").then(|| {
        rt.call(
            "receipt.start",
            json!({"actor": "tool.call", "target": target, "inputs": args, "mutation": false}),
        )
        .ok()
        .and_then(|r| r["id"].as_str().map(String::from))
    });
    let done = |outcome: &str, exit: Option<i32>, note: Option<&str>| {
        if let Some(Some(id)) = &receipt {
            let _ = rt.call(
                "receipt.finish",
                json!({"id": id, "outcome": outcome, "exit": exit, "note": note}),
            );
        }
    };
    let result = if t.kind == "mcp" {
        mcp_call(&t, p, &args, &literals)
    } else {
        let argv = build_argv(&t, &args)?;
        run_cli(&t, &argv).map(|r| {
            let parsed = (t.output == "json" && !r.timed_out)
                .then(|| serde_json::from_str::<Value>(r.stdout.trim()))
                .map(|x| x.map_err(|e| e.to_string()));
            let (stdout, shown) = scrubbed_output(&r.stdout, parsed.as_ref().and_then(|x| x.as_ref().ok()), &literals);
            json!({"exit": r.code, "ok": r.code == Some(0) && !r.timed_out, "timed_out": r.timed_out, "elapsed_ms": r.elapsed_ms,
                "stdout": stdout, "stderr": scrub(&r.stderr),
                "parsed": shown,
                "parse_error": parsed.and_then(|x| x.err()).map(|e| scrub(&e)),
                "output_declared": t.output})
        })
    };
    // Never let a secret reach a receipt note or the caller through an error message.
    let result = result.map_err(|e| err(&e.code, scrub(&e.message)));
    match &result {
        Ok(v) if v["timed_out"] == true => done(
            "unknown",
            None,
            Some("timed out and was killed: the effect is not known"),
        ),
        Ok(v) if v["ok"] == true => done("succeeded", v["exit"].as_i64().map(|x| x as i32), None),
        Ok(v) => done(
            "failed",
            v["exit"].as_i64().map(|x| x as i32),
            v["error"].as_str(),
        ),
        // A write whose `tools/call` was sent but whose reply timed out or whose transport dropped
        // may have taken effect: record it as an uncertain transport error, not a safe-to-retry
        // failure (see `mcp_call`).
        Err(e) if e.code == "effect_unknown" => done("transport_error", None, Some(&e.message)),
        Err(e) => done("failed", None, Some(&e.message)),
    }
    let mut v = result?;
    v["receipt"] = json!(receipt.flatten());
    Ok(v)
}

// ---------------------------------------------------------------- MCP stdio client

struct Mcp {
    child: Child,
    stdin: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
    next: u64,
    deadline: Instant,
}

impl Mcp {
    fn start(t: &Tool) -> Result<Mcp, crate::proto::ErrorBody> {
        let mut child = spawn(t, &t.argv, true)?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| err("spawn_failed", "no stdin"))?;
        let out = child
            .stdout
            .take()
            .ok_or_else(|| err("spawn_failed", "no stdout"))?;
        let _ = crate::childenv::Capture::spawn(child.stderr.take(), OUT_CAP); // drained and discarded: diagnostics only
        let (tx, rx) = mpsc::channel();
        crate::runtime::lifecycle::spawn_tracked(move || {
            let mut r = BufReader::new(out.take(OUT_CAP as u64 * 4));
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 0) {
                if tx.send(std::mem::take(&mut line)).is_err() {
                    break;
                }
            }
        });
        Ok(Mcp {
            child,
            stdin,
            lines: rx,
            next: 1,
            deadline: Instant::now() + Duration::from_millis(t.timeout_ms),
        })
    }

    fn send(&mut self, v: &Value) -> Result<(), crate::proto::ErrorBody> {
        writeln!(self.stdin, "{v}")
            .and_then(|_| self.stdin.flush())
            .map_err(|e| err("transport_error", format!("server closed its input: {e}")))
    }

    /// One request and its reply (notifications and unrelated lines from the server are skipped).
    fn request(&mut self, method: &str, params: Value) -> Result<Value, crate::proto::ErrorBody> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => {
                    err("timeout", format!("{method}: no reply in time"))
                }
                mpsc::RecvTimeoutError::Disconnected => {
                    err("transport_error", format!("{method}: the server ended"))
                }
            })?;
            let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if msg["id"] != json!(id) {
                continue;
            }
            if let Some(e) = msg.get("error") {
                return Err(err(
                    "tool_error",
                    clean_text(e["message"].as_str().unwrap_or("error"), 500),
                ));
            }
            return Ok(msg["result"].clone());
        }
    }

    fn handshake(&mut self) -> Result<Value, crate::proto::ErrorBody> {
        let init = self.request(
            "initialize",
            json!({"protocolVersion": MCP_PROTOCOL, "capabilities": {}, "clientInfo": {"name": "seyal", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        self.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(init)
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        crate::childenv::kill_group(&mut self.child);
    }
}

fn discover(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let name = str_arg(p, "name")?;
    let t = get(rt, name)?;
    if t.kind != "mcp" {
        return Err(err("invalid_params", format!("{name} is not an mcp tool")));
    }
    let mut c = Mcp::start(&t)?;
    let init = c.handshake()?;
    // A server that does not advertise tools has nothing to discover: say so, do not guess.
    let advertises = init["capabilities"]["tools"].is_object();
    let tools = if advertises {
        c.request("tools/list", json!({}))?
    } else {
        json!({"tools": []})
    };
    let list: Vec<Value> = tools["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .take(256)
        .map(|x| {
            let n = clean_text(x["name"].as_str().unwrap_or(""), 128);
            json!({"name": n, "description": clean_text(x["description"].as_str().unwrap_or(""), 500),
                "input_schema": x["inputSchema"], "allowed": t.allow.contains(&n)})
        })
        .collect();
    let summary = json!({"protocol": init["protocolVersion"], "server": {"name": clean_text(init["serverInfo"]["name"].as_str().unwrap_or(""), 100),
        "version": clean_text(init["serverInfo"]["version"].as_str().unwrap_or(""), 50)},
        "advertises_tools": advertises, "tools": list, "at_ms": now_ms(),
        "missing_allowed": t.allow.iter().filter(|a| !list.iter().any(|x| x["name"] == a.as_str())).collect::<Vec<_>>()});
    if let Some(x) = rt.automation_file().edit()?.tools.tools.get_mut(name) {
        x.discovered = Some(summary.clone());
    }
    rt.automation_file().commit()?;
    Ok(summary)
}

/// Top-level check of `args` against a JSON-schema `required` list and simple property types.
fn check_schema(schema: &Value, args: &Value) -> Result<(), crate::proto::ErrorBody> {
    let obj = args
        .as_object()
        .ok_or_else(|| err("invalid_params", "args must be an object"))?;
    for r in schema["required"].as_array().into_iter().flatten() {
        if let Some(k) = r.as_str()
            && !obj.contains_key(k)
        {
            return Err(err(
                "invalid_params",
                format!("{k} is required by the tool's schema"),
            ));
        }
    }
    for (k, v) in obj {
        if let Some(ty) = schema["properties"][k]["type"].as_str() {
            let ok = match ty {
                "string" => v.is_string(),
                "number" => v.is_number(),
                "integer" => v.is_i64() || v.is_u64(),
                "boolean" => v.is_boolean(),
                "object" => v.is_object(),
                "array" => v.is_array(),
                _ => true,
            };
            if !ok {
                return Err(err("invalid_params", format!("{k} must be {ty}")));
            }
        } else if schema["additionalProperties"] == false && schema["properties"].get(k).is_none() {
            return Err(err(
                "invalid_params",
                format!("{k} is not a property of the tool"),
            ));
        }
    }
    Ok(())
}

fn mcp_call(t: &Tool, p: &Value, args: &Value, literals: &[String]) -> CallResult {
    let tool = str_arg(p, "tool")?;
    if !t.allow.iter().any(|a| a == tool) {
        return Err(err(
            "denied",
            format!("{tool} is not in this tool's allow list"),
        ));
    }
    let started = Instant::now();
    let mut c = Mcp::start(t)?;
    let init = c.handshake()?;
    if !init["capabilities"]["tools"].is_object() {
        return Err(err("unsupported", "the server does not advertise tools"));
    }
    // The server's own schema is authoritative: fetch it and validate before calling.
    let listed = c.request("tools/list", json!({}))?;
    let schema = listed["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|x| x["name"] == tool)
        .map(|x| x["inputSchema"].clone())
        .ok_or_else(|| err("not_found", format!("the server does not offer {tool}")))?;
    check_schema(&schema, args)?;
    // Everything above happens before the call is sent, so a timeout or dropped transport there is
    // a plain failure. Once a writing tool's `tools/call` has gone out, a timeout or transport
    // loss leaves the effect unknown (the server may have applied the write): tag it so the
    // caller records an uncertain outcome rather than a safe-to-retry failure. A tool declared
    // `read` changes nothing, so its failure keeps its own code.
    let r = c
        .request("tools/call", json!({"name": tool, "arguments": args}))
        .map_err(|e| {
            if t.effect == "write" && matches!(e.code.as_str(), "timeout" | "transport_error") {
                err(
                    "effect_unknown",
                    format!(
                        "tools/call {tool}: {} (the request was sent, so its effect is not known)",
                        e.message
                    ),
                )
            } else {
                e
            }
        })?;
    let text: String = r["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| (x["type"] == "text").then(|| x["text"].as_str()).flatten())
        .collect::<Vec<_>>()
        .join("\n");
    let is_error = r["isError"] == true;
    // MCP output (success text or an error result) is untrusted and may echo a secret; scrub it
    // and the parsed value with the same rules the CLI path uses.
    let parsed = (t.output == "json").then(|| serde_json::from_str::<Value>(text.trim()));
    let (stdout, shown) = scrubbed_output(
        &text,
        parsed.as_ref().and_then(|x| x.as_ref().ok()),
        literals,
    );
    Ok(
        json!({"ok": !is_error, "is_error": is_error, "timed_out": false, "elapsed_ms": started.elapsed().as_millis() as u64,
        "stdout": stdout, "stderr": "",
        "non_text_content": r["content"].as_array().into_iter().flatten().filter(|x| x["type"] != "text").count(),
        "parsed": shown,
        "parse_error": parsed.and_then(|x| x.err().map(|e| crate::redact::scrub(&e.to_string(), literals))),
        "protocol": init["protocolVersion"], "output_declared": t.output}),
    )
}

#[cfg(test)]
mod group_tests {
    use super::*;

    fn tool(timeout_ms: u64) -> Tool {
        Tool {
            kind: "cli".into(),
            argv: vec![],
            params: vec![],
            output: "text".into(),
            timeout_ms,
            effect: "read".into(),
            env: vec![],
            allow: vec![],
            discovered: None,
        }
    }

    /// ARCH-F19-05: the declared-tool runner returns at its timeout even when a grandchild holds
    /// the output pipes, with what was written before.
    #[test]
    fn a_tool_timeout_kills_the_group_and_does_not_wait_for_a_grandchild() {
        let argv: Vec<String> = ["/bin/sh", "-c", "echo before; sleep 40 & sleep 30"]
            .map(String::from)
            .to_vec();
        let t = Instant::now();
        let r = run_cli(&tool(1000), &argv).ok().unwrap();
        assert!(r.timed_out);
        // Returned at its 1 s timeout, not after the 30 s the process or the 40 s the grandchild
        // would have held the call (the bound is a failure deadline, far above the timeout).
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
        assert!(r.stdout.contains("before"), "{:?}", r.stdout);
    }

    #[test]
    fn placeholders_are_substituted_in_one_pass() {
        // UIX-06: a value holding `{b}` stays literal; before, the next parameter expanded it.
        let param = |name: &str, dash: bool| Param {
            name: name.into(),
            required: false,
            max_len: None,
            choices: None,
            pattern: None,
            allow_dash: dash,
        };
        let t = Tool {
            kind: "x".into(),
            argv: vec![
                "tool".into(),
                "--a={a}".into(),
                "{b}".into(),
                "{a}{c}".into(),
            ],
            params: vec![param("a", false), param("b", true), param("c", false)],
            output: "text".into(),
            timeout_ms: 1000,
            effect: "read".into(),
            env: vec![],
            allow: vec![],
            discovered: None,
        };
        let argv = build_argv(&t, &json!({"a": "{b}", "b": "--evil"})).unwrap();
        assert_eq!(argv, ["tool", "--a={b}", "--evil"]);
    }
}

#[cfg(test)]
mod scrub_tests {
    use super::*;

    #[test]
    fn ordinary_data_keeps_its_value_and_type() {
        let v = json!({
            "next_page_token": "abc", "nextPageToken": "def", "NextToken": "g",
            "token_count": 42, "tokens": 7, "max_tokens": 100, "maxTokens": 5,
            "input_tokens": 3, "usage": {"total_tokens": {"in": 1, "out": [2]}},
            "token_expires_in": 3600, "secretary": "Sam", "secretarial_notes": 2,
            "author": "x", "cursor": "q", "password": null, "has_token": true,
        });
        assert_eq!(scrub_result(&v, &[]), v);
    }

    #[test]
    fn secrets_never_survive_whatever_their_type() {
        for key in [
            "password",
            "PassWord",
            "user_passwd",
            "passphrase",
            "secret",
            "client_secret",
            "clientSecret",
            "secretaryPassword",
            "api_key",
            "apiKey",
            "x-api-key",
            "authorization",
            "bearer",
            "private_key",
            "token",
            "Token",
            "access_token",
            "accessToken",
            "refresh_token",
            "authtoken",
            "session_token",
            "page_token_secret",
            "secret_count",
            "password_max",
            "token_max_password",
            "csrfToken",
        ] {
            for val in [
                json!("hunter2"),
                json!(123456),
                json!(["hunter2"]),
                json!({"v": "hunter2"}),
            ] {
                let out = scrub_result(&json!({ key: val }), &[]);
                assert_eq!(out[key], "[redacted]", "{key}: {val}");
            }
        }
        // A quantity's name does not excuse text.
        for key in ["tokens", "token_count", "max_tokens"] {
            let out = scrub_result(&json!({ key: ["hunter2"] }), &[]);
            assert_eq!(out[key], "[redacted]", "{key}");
        }
        // A page cursor is still scrubbed for what it holds.
        let out = scrub_result(&json!({"next_page_token": "sk-AAAABBBBCCCCDDDD1234"}), &[]);
        assert_eq!(out["next_page_token"], "[redacted]");
        let lit = vec!["opensesame".to_string()];
        let out = scrub_result(&json!({"page_token": "a-opensesame"}), &lit);
        assert_eq!(out["page_token"], "a-[redacted]");
    }

    #[test]
    fn the_text_returned_holds_nothing_the_parsed_value_hides() {
        let raw = r#"{"password": "hunter2", "tokens": 7}"#;
        let v: Value = serde_json::from_str(raw).unwrap();
        let (stdout, parsed) = scrubbed_output(raw, Some(&v), &[]);
        assert!(!stdout.contains("hunter2"), "{stdout}");
        assert_eq!(parsed, Some(json!({"password": "[redacted]", "tokens": 7})));
        // Nothing hidden: the text is as the tool wrote it.
        let raw = r#"{ "tokens": 7 }"#;
        let v: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(scrubbed_output(raw, Some(&v), &[]).0, raw);
    }
}
