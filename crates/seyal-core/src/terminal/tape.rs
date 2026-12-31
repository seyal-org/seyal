//! Tape workflows (SCRIPT-022/023): a small versioned, declarative script of terminal steps.
//!
//! ```text
//! tape 1
//! on_error stop        # or: continue
//! type "echo hi"       # typed text (no control characters)
//! send "\r"            # raw bytes with escapes \n \r \t \e \\ \" \xNN
//! wait "hi" 5000       # screen contains text within timeout_ms
//! sleep 200
//! assert "hi"          # screen contains text now
//! assert_not "error"
//! set NAME "value"     # variable; `${NAME}` is substituted in later arguments
//! include "name"       # statements of a caller-supplied include (never read from disk)
//! ```
//! Variables are plain text: values given by the caller win over `set`, `${NAME}` of an
//! undefined name is an error, `\$` is a literal `$`, and substitution happens on decoded
//! arguments so a value can never add statements or break out of a quoted string. Includes
//! come only from the `includes` map the caller passes (name -> text); there is no file access,
//! includes nest at most 3 deep, and cycles are errors.
//! Parsing never touches a session. Running needs the caller's explicit `confirm`, so an
//! untrusted tape can be read and dry-run but never auto-executes.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

pub(crate) const MAX_STEPS: usize = 500;
pub(crate) const MAX_TEXT: usize = 64 * 1024;
pub(crate) const MAX_SLEEP_MS: u64 = 60_000;
pub(crate) const MAX_TOTAL_MS: u64 = 300_000;
pub(crate) const VERSION: u32 = 1;
pub(crate) const MAX_VARS: usize = 64;
pub(crate) const MAX_VALUE: usize = 4096;
pub(crate) const MAX_INCLUDE_DEPTH: usize = 3;
pub(crate) const MAX_INCLUDES: usize = 20;
/// Hard cap on the total bytes argument substitution may produce across the whole tape.
/// Variable references multiply: a 4 KB value repeated across the tape and its includes can
/// blow past a gigabyte (a DoS reachable from the `read`-scoped `tape.parse`). Charging every
/// produced byte against one shared budget refuses the tape before any large buffer is built.
pub(crate) const MAX_EXPANDED: usize = 4 * 1024 * 1024;

/// Caller-supplied inputs: variables (win over `set`) and named include texts.
#[derive(Default)]
pub(crate) struct Opts {
    pub vars: BTreeMap<String, String>,
    pub includes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Type(String),
    Send(Vec<u8>),
    Wait(String, u64),
    Sleep(u64),
    Assert(String),
    AssertNot(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub line: usize,
    pub op: Op,
    /// Include the step came from; empty for the tape itself.
    pub src: String,
}

impl Step {
    pub(crate) fn name(&self) -> &'static str {
        match self.op {
            Op::Type(_) => "type",
            Op::Send(_) => "send",
            Op::Wait(..) => "wait",
            Op::Sleep(_) => "sleep",
            Op::Assert(_) => "assert",
            Op::AssertNot(_) => "assert_not",
        }
    }
    pub(crate) fn summary(&self) -> Value {
        let detail = match &self.op {
            Op::Type(t) | Op::Assert(t) | Op::AssertNot(t) => json!(t),
            Op::Send(b) => json!(String::from_utf8_lossy(b).escape_debug().to_string()),
            Op::Wait(t, ms) => json!({"text": t, "timeout_ms": ms}),
            Op::Sleep(ms) => json!(ms),
        };
        let mut v = json!({"line": self.line, "op": self.name(), "arg": detail});
        if !self.src.is_empty() {
            v["include"] = json!(self.src);
        }
        v
    }
}

pub(crate) struct Tape {
    pub steps: Vec<Step>,
    pub continue_on_error: bool,
    pub errors: Vec<(usize, String)>,
    /// Variables in effect at the end (caller's and `set`).
    pub vars: BTreeMap<String, String>,
}

fn valid_var(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && !n.starts_with(|c: char| c.is_ascii_digit())
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Reads `${NAME}` starting at b[*i] == '$'; returns the value and advances past `}`.
fn expand(b: &[char], i: &mut usize, vars: &BTreeMap<String, String>) -> Result<String, String> {
    let close = b[*i..]
        .iter()
        .position(|c| *c == '}')
        .ok_or("unterminated ${")?;
    let name: String = b[*i + 2..*i + close].iter().collect();
    *i += close + 1;
    if !valid_var(&name) {
        return Err(format!("bad variable name {name:?}"));
    }
    vars.get(&name)
        .cloned()
        .ok_or_else(|| format!("undefined variable {name}"))
}

/// Splits `word args...`; quoted arguments decode escapes. Every byte produced is charged against
/// `budget` (shared across the whole tape) so variable substitution cannot amplify a small tape
/// into an unbounded allocation.
fn args(
    rest: &str,
    vars: &BTreeMap<String, String>,
    budget: &mut usize,
) -> Result<Vec<Vec<u8>>, String> {
    // Charges `n` produced bytes against the shared budget, refusing (and spending the rest, so
    // the caller stops early) once more than `MAX_EXPANDED` bytes of output would be built.
    let charge = |budget: &mut usize, n: usize| -> Result<(), String> {
        match budget.checked_sub(n) {
            Some(left) => {
                *budget = left;
                Ok(())
            }
            None => {
                *budget = 0;
                Err(format!(
                    "tape argument expansion exceeds the {MAX_EXPANDED}-byte limit"
                ))
            }
        }
    };
    let mut out = vec![];
    let b: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_whitespace() {
            i += 1;
        } else if b[i] == '#' {
            break;
        } else if b[i] == '"' {
            i += 1;
            let mut v: Vec<u8> = vec![];
            loop {
                let c = *b.get(i).ok_or("unterminated string")?;
                i += 1;
                match c {
                    '"' => break,
                    '$' if b.get(i) == Some(&'{') => {
                        i -= 1;
                        let s = expand(&b, &mut i, vars)?;
                        charge(budget, s.len())?;
                        v.extend(s.into_bytes());
                    }
                    '\\' => {
                        let e = *b.get(i).ok_or("bad escape")?;
                        i += 1;
                        charge(budget, 1)?;
                        match e {
                            'n' => v.push(b'\n'),
                            'r' => v.push(b'\r'),
                            't' => v.push(b'\t'),
                            'e' => v.push(0x1b),
                            '\\' => v.push(b'\\'),
                            '"' => v.push(b'"'),
                            '$' => v.push(b'$'),
                            'x' => {
                                let h: String =
                                    b.get(i..i + 2).ok_or("bad \\x escape")?.iter().collect();
                                v.push(u8::from_str_radix(&h, 16).map_err(|_| "bad \\x escape")?);
                                i += 2;
                            }
                            _ => return Err(format!("unknown escape \\{e}")),
                        }
                    }
                    c => {
                        charge(budget, c.len_utf8())?;
                        v.extend(c.to_string().as_bytes());
                    }
                }
            }
            out.push(v);
        } else {
            let mut v = String::new();
            while i < b.len() && !b[i].is_whitespace() {
                if b[i] == '$' && b.get(i + 1) == Some(&'{') {
                    let s = expand(&b, &mut i, vars)?;
                    charge(budget, s.len())?;
                    v.push_str(&s);
                } else {
                    charge(budget, b[i].len_utf8())?;
                    v.push(b[i]);
                    i += 1;
                }
            }
            out.push(v.into_bytes());
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn parse(text: &str) -> Tape {
    parse_with(text, &Opts::default())
}

struct St<'a> {
    opts: &'a Opts,
    header: bool,
    total: u64,
    includes: usize,
    stack: Vec<String>,
    locked: HashSet<String>,
    full: bool,
    /// Bytes of argument output still allowed across the whole tape (see `MAX_EXPANDED`).
    expand_budget: usize,
}

pub(crate) fn parse_with(text: &str, opts: &Opts) -> Tape {
    let mut t = Tape {
        steps: vec![],
        continue_on_error: false,
        errors: vec![],
        vars: opts.vars.clone(),
    };
    if opts.vars.len() > MAX_VARS
        || opts.includes.len() > MAX_INCLUDES
        || opts
            .vars
            .iter()
            .any(|(k, v)| !valid_var(k) || v.len() > MAX_VALUE)
        || opts.includes.values().any(|v| v.len() > MAX_TEXT)
    {
        t.errors.push((
            0,
            format!(
                "vars/includes out of bounds (max {MAX_VARS} vars of {MAX_VALUE} bytes with names [A-Za-z_][A-Za-z0-9_]*, {MAX_INCLUDES} includes of {MAX_TEXT} bytes)"
            ),
        ));
        return t;
    }
    if text.len() > MAX_TEXT {
        t.errors
            .push((0, format!("tape larger than {MAX_TEXT} bytes")));
        return t;
    }
    let mut st = St {
        opts,
        header: false,
        total: 0,
        includes: 0,
        stack: vec![],
        locked: opts.vars.keys().cloned().collect(),
        full: false,
        expand_budget: MAX_EXPANDED,
    };
    run_text(&mut t, &mut st, text, "", 0);
    if !st.header && !text.trim().is_empty() && t.errors.is_empty() {
        t.errors.push((1, "missing `tape 1` header".into()));
    }
    t
}

fn run_text(t: &mut Tape, st: &mut St, text: &str, src: &str, depth: usize) {
    let top = depth == 0;
    let mut header = !top; // includes may omit the header
    let mut seen = false;
    for (i, raw) in text.lines().enumerate() {
        if st.full {
            return;
        }
        let n = i + 1;
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (word, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let a = match args(rest, &t.vars, &mut st.expand_budget) {
            Ok(a) => a,
            Err(e) => {
                t.errors.push((n, ctx(src, e)));
                // The expansion budget is shared across the tape; once it is spent no further
                // statement can produce output, so stop rather than re-reporting every line.
                if st.expand_budget == 0 {
                    st.full = true;
                    return;
                }
                continue;
            }
        };
        let s = |k: usize| -> Result<String, String> {
            String::from_utf8(a.get(k).cloned().ok_or("missing argument")?)
                .map_err(|_| "not utf-8".to_string())
        };
        let num = |k: usize| -> Result<u64, String> {
            s(k)?.parse().map_err(|_| "expected a number".to_string())
        };
        if word == "tape" {
            match num(0) {
                Ok(v) if v == VERSION as u64 && !seen => {
                    header = true;
                    seen = true;
                }
                Ok(v) if v != VERSION as u64 => t.errors.push((
                    n,
                    ctx(
                        src,
                        format!("unsupported tape version {v}; this build reads {VERSION}"),
                    ),
                )),
                _ => t
                    .errors
                    .push((n, ctx(src, "bad or repeated `tape 1` header".into()))),
            }
            if top {
                st.header = header;
            }
            continue;
        }
        if !header {
            t.errors
                .push((n, "the first statement must be `tape 1`".into()));
            header = true; // report once
            st.header = true;
        }
        let op = (|| -> Result<Option<Op>, String> {
            Ok(Some(match word {
                "on_error" => {
                    match s(0)?.as_str() {
                        "stop" => t.continue_on_error = false,
                        "continue" => t.continue_on_error = true,
                        _ => return Err("on_error takes stop or continue".into()),
                    }
                    return Ok(None);
                }
                "set" => {
                    let name = String::from_utf8(a.first().cloned().ok_or("missing name")?)
                        .map_err(|_| "not utf-8")?;
                    let val = s(1)?;
                    if !valid_var(&name) {
                        return Err(format!("bad variable name {name:?}"));
                    }
                    if val.len() > MAX_VALUE {
                        return Err(format!("value longer than {MAX_VALUE} bytes"));
                    }
                    if !st.locked.contains(&name) {
                        if !t.vars.contains_key(&name) && t.vars.len() >= MAX_VARS {
                            return Err(format!("more than {MAX_VARS} variables"));
                        }
                        t.vars.insert(name, val);
                    }
                    return Ok(None);
                }
                "include" => {
                    let name = s(0)?;
                    return Err(format!("\u{0}include:{name}"));
                }
                "type" => {
                    let x = s(0)?;
                    if x.chars().any(|c| c.is_control()) {
                        return Err(
                            "type text may not contain control characters (use send)".into()
                        );
                    }
                    Op::Type(x)
                }
                "send" => Op::Send(a.first().cloned().ok_or("missing argument")?),
                "enter" => Op::Send(b"\r".to_vec()),
                "wait" => Op::Wait(
                    s(0)?,
                    if a.len() > 1 {
                        num(1)?.min(MAX_SLEEP_MS)
                    } else {
                        10_000
                    },
                ),
                "sleep" => {
                    let ms = num(0)?;
                    if ms > MAX_SLEEP_MS {
                        return Err(format!("sleep is limited to {MAX_SLEEP_MS} ms"));
                    }
                    Op::Sleep(ms)
                }
                "assert" => Op::Assert(s(0)?),
                "assert_not" => Op::AssertNot(s(0)?),
                other => return Err(format!("unknown statement {other}")),
            }))
        })();
        match op {
            Ok(Some(op)) => {
                st.total += match &op {
                    Op::Wait(_, ms) => *ms,
                    Op::Sleep(ms) => *ms,
                    _ => 0,
                };
                if t.steps.len() >= MAX_STEPS {
                    t.errors
                        .push((n, ctx(src, format!("more than {MAX_STEPS} steps"))));
                    st.full = true;
                    return;
                }
                if st.total > MAX_TOTAL_MS {
                    t.errors.push((
                        n,
                        ctx(
                            src,
                            format!("total wait and sleep exceeds {MAX_TOTAL_MS} ms"),
                        ),
                    ));
                    st.full = true;
                    return;
                }
                t.steps.push(Step {
                    line: n,
                    op,
                    src: src.to_string(),
                });
            }
            Ok(None) => {}
            Err(e) => match e.strip_prefix("\u{0}include:") {
                Some(name) => include(t, st, name, n, src, depth),
                None => t.errors.push((n, ctx(src, e))),
            },
        }
    }
}

fn ctx(src: &str, e: String) -> String {
    if src.is_empty() {
        e
    } else {
        format!("in include {src:?}: {e}")
    }
}

fn include(t: &mut Tape, st: &mut St, name: &str, line: usize, src: &str, depth: usize) {
    let mut fail = |m: String| t.errors.push((line, ctx(src, m)));
    if depth >= MAX_INCLUDE_DEPTH {
        return fail(format!("includes nest more than {MAX_INCLUDE_DEPTH} deep"));
    }
    if st.stack.iter().any(|s| s == name) {
        return fail(format!("include cycle through {name:?}"));
    }
    st.includes += 1;
    if st.includes > MAX_INCLUDES {
        return fail(format!("more than {MAX_INCLUDES} includes"));
    }
    let Some(text) = st.opts.includes.get(name) else {
        return fail(format!(
            "no include named {name:?} was supplied (includes come only from the call)"
        ));
    };
    st.stack.push(name.to_string());
    let before = t.errors.len();
    run_text(t, st, text, name, depth + 1);
    st.stack.pop();
    // Errors inside an include are reported at the including line, the include named in the text.
    for e in &mut t.errors[before..] {
        e.1 = format!("line {}: {}", e.0, e.1);
        e.0 = line;
    }
}

fn quote(b: &[u8]) -> String {
    let mut s = String::from("\"");
    for &c in b {
        match c {
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b'\t' => s.push_str("\\t"),
            0x1b => s.push_str("\\e"),
            b'\\' => s.push_str("\\\\"),
            b'"' => s.push_str("\\\""),
            // `${` starts a variable reference on replay, so a literal `$` must be escaped.
            b'$' => s.push_str("\\$"),
            // Escape controls and every non-ASCII byte: `c as char` would map 0x80..=0xff to a
            // Latin-1 code point and re-encode it as multi-byte UTF-8, corrupting the round trip.
            c if !(0x20..0x7f).contains(&c) => s.push_str(&format!("\\x{c:02x}")),
            c => s.push(c as char),
        }
    }
    s.push('"');
    s
}

/// One recorded input.
pub(crate) struct Recorded {
    pub at_ms: u64,
    pub bytes: Vec<u8>,
    pub typed: bool,
    pub secret: bool,
}

/// Renders recorded inputs as an editable tape; gaps become `sleep`, secrets are omitted.
pub(crate) fn render(items: &[Recorded]) -> String {
    let mut out =
        String::from("tape 1\n# recorded; review before running. Secrets were omitted.\n");
    let mut last: Option<u64> = None;
    for r in items {
        if let Some(prev) = last {
            let gap = r.at_ms.saturating_sub(prev);
            if gap >= 400 {
                out.push_str(&format!("sleep {}\n", (gap / 50 * 50).min(MAX_SLEEP_MS)));
            }
        }
        last = Some(r.at_ms);
        if r.secret {
            out.push_str("# [secret input omitted]\n");
        } else if r.typed && !r.bytes.iter().any(|b| b.is_ascii_control()) {
            out.push_str(&format!("type {}\n", quote(&r.bytes)));
        } else {
            out.push_str(&format!("send {}\n", quote(&r.bytes)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps_escapes_and_reports_line_errors() {
        let t = parse(
            "tape 1\n# c\non_error continue\ntype \"echo \\\"hi\\\"\"\nsend \"\\r\\x03\\e\"\nwait \"hi\" 2000\nsleep 50\nassert \"a b\"\nassert_not x\nbogus 1\nsleep 999999\ntype \"a\\nb\"\n",
        );
        let ops: Vec<&str> = t.steps.iter().map(|s| s.name()).collect();
        assert_eq!(
            ops,
            ["type", "send", "wait", "sleep", "assert", "assert_not"]
        );
        assert!(t.continue_on_error);
        assert_eq!(t.steps[0].op, Op::Type("echo \"hi\"".into()));
        assert_eq!(t.steps[1].op, Op::Send(vec![b'\r', 3, 0x1b]));
        let lines: Vec<usize> = t.errors.iter().map(|e| e.0).collect();
        assert_eq!(lines, [10, 11, 12]);
    }

    #[test]
    fn header_version_and_limits() {
        assert!(!parse("type \"x\"\n").errors.is_empty());
        assert!(parse("tape 2\n").errors[0].1.contains("unsupported"));
        let many = format!("tape 1\n{}", "send \"a\"\n".repeat(MAX_STEPS + 1));
        assert!(
            parse(&many)
                .errors
                .iter()
                .any(|e| e.1.contains("more than"))
        );
        assert!(parse("").errors.is_empty());
    }

    #[test]
    fn expansion_is_bounded_and_refused_before_allocating() {
        // A tiny tape whose argument would expand past the budget is refused, not allocated.
        let value = "a".repeat(MAX_VALUE); // 4 KiB
        let refs = MAX_EXPANDED / MAX_VALUE + 2; // enough `${A}` to cross the budget
        let mut src = format!("tape 1\nset A \"{value}\"\ntype \"");
        src.push_str(&"${A}".repeat(refs));
        src.push_str("\"\n");
        assert!(
            src.len() < MAX_TEXT,
            "crafted tape stays small: {}",
            src.len()
        );
        let t = parse(&src);
        assert!(
            t.errors
                .iter()
                .any(|(_, m)| m.contains("expansion exceeds")),
            "expected an expansion-limit error, got {:?}",
            t.errors
        );
    }

    #[test]
    fn render_round_trips_non_ascii_and_dollar() {
        // A recorded tape must reproduce non-ASCII bytes and literal `${` on replay (not corrupt
        // them or trigger variable expansion).
        let items = vec![
            Recorded {
                at_ms: 0,
                bytes: "café ${HOME}".as_bytes().to_vec(),
                typed: true,
                secret: false,
            },
            Recorded {
                at_ms: 10,
                bytes: vec![0xe2, 0x9c, 0x93, b'\r'],
                typed: false,
                secret: false,
            },
        ];
        let text = render(&items);
        let t = parse(&text);
        assert!(t.errors.is_empty(), "{:?} / {text}", t.errors);
        match &t.steps[0].op {
            Op::Type(s) => assert_eq!(s.as_bytes(), "café ${HOME}".as_bytes()),
            other => panic!("expected type, got {other:?}"),
        }
        match &t.steps[1].op {
            Op::Send(b) => assert_eq!(b, &vec![0xe2, 0x9c, 0x93, b'\r']),
            other => panic!("expected send, got {other:?}"),
        }
    }

    #[test]
    fn render_round_trips_and_omits_secrets() {
        let items = vec![
            Recorded {
                at_ms: 0,
                bytes: b"ls".to_vec(),
                typed: true,
                secret: false,
            },
            Recorded {
                at_ms: 1200,
                bytes: b"\r".to_vec(),
                typed: false,
                secret: false,
            },
            Recorded {
                at_ms: 1300,
                bytes: b"hunter2".to_vec(),
                typed: true,
                secret: true,
            },
        ];
        let text = render(&items);
        assert!(!text.contains("hunter2"));
        let t = parse(&text);
        assert!(t.errors.is_empty(), "{:?}", t.errors);
        let ops: Vec<&str> = t.steps.iter().map(|s| s.name()).collect();
        assert_eq!(ops, ["type", "sleep", "send"]);
    }
}
