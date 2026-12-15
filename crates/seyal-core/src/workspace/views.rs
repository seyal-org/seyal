//! Structured result views (WORK-011) and plugin result blocks (SCRIPT-021).
//!
//! A view is *data derived from* output, never the output itself: `view.from_output` returns a
//! validated view plus the size and SHA-256 of the raw text it came from, and nothing here touches
//! stdout, job logs or pipelines. Kinds: `json`, `table`, `diff`, `artifact`. Every view is
//! validated against fixed limits and has control characters replaced, so a client renders it as
//! text and shapes without executing or interpreting anything.
//!
//! A block is a view a plugin action returned (`block.run`): the action runs under the same
//! approval and scope rules as any plugin action, its JSON result is validated here, and what
//! comes back is data only. Invalid blocks are reported and dropped, never partially rendered.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const MAX_INPUT: usize = 1 << 20;
pub const MAX_ROWS: usize = 1000;
pub const MAX_COLS: usize = 64;
pub const MAX_CELL: usize = 4096;
pub const MAX_DEPTH: usize = 16;
pub const MAX_FILES: usize = 200;
pub const MAX_DIFF_LINES: usize = 20_000;
pub const MAX_BLOCKS: usize = 32;
pub const KINDS: &[&str] = &["json", "table", "diff", "artifact"];

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "view.kinds",
        description: "The structured view kinds (json, table, diff, artifact) and their limits",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "view.validate",
        description: "Validate and normalize an untrusted view {kind, ...}; control characters become spaces. Returns the view or the path of the first problem",
        scope: "read",
        params: "{view}",
    },
    ActionSpec {
        name: "view.from_output",
        description: "Derive a view from raw text (json | table from tsv/csv | diff from a unified diff). The raw text is not modified or stored: the result carries its byte count and sha256 so a client can show both",
        scope: "read",
        params: "{kind:'json'|'table'|'diff', text}",
    },
    ActionSpec {
        name: "block.run",
        description: "Run an active plugin action and render its result as data blocks. The action must return {blocks:[view]} or one view; invalid blocks are dropped and reported. The action keeps its own scope, target and approval rules; clients receive data only",
        scope: "control",
        params: "{action:'plugin.<name>.<action>', params?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "view.kinds" => Ok(json!({"kinds": KINDS, "limits": {
            "input_bytes": MAX_INPUT, "rows": MAX_ROWS, "columns": MAX_COLS, "cell_bytes": MAX_CELL,
            "json_depth": MAX_DEPTH, "diff_files": MAX_FILES, "diff_lines": MAX_DIFF_LINES, "blocks": MAX_BLOCKS},
            "note": "views are derived data; raw output is never changed"})),
        "view.validate" => normalize(&p["view"])
            .map(|v| json!({"view": v}))
            .map_err(|e| err("invalid_view", e)),
        "view.from_output" => {
            let kind = str_arg(&p, "kind")?;
            let text = p["text"]
                .as_str()
                .ok_or_else(|| err("invalid_params", "text (string) is required"))?;
            if text.len() > MAX_INPUT {
                return Err(err("too_large", format!("text exceeds {MAX_INPUT} bytes")));
            }
            let view = from_text(kind, text).map_err(|e| err("invalid_view", e))?;
            Ok(
                json!({"view": view, "raw": {"bytes": text.len(), "sha256": crate::work::sha256_hex(text.as_bytes())}}),
            )
        }
        "block.run" => block_run(rt, &p),
        _ => Err(err("unknown_method", format!("no action {m}"))),
    }
}

fn block_run(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let action = str_arg(p, "action")?;
    if crate::plugins::directory::split(action).is_none() {
        return Err(err(
            "invalid_params",
            "action must be a plugin action (plugin.<name>.<action>)",
        ));
    }
    let inner = p.get("params").cloned().unwrap_or_else(|| json!({}));
    // The plugin action is gated as the caller, exactly as a direct call would be.
    rt.gate(&crate::access::current(), action, &inner)?;
    let out = rt.call(action, inner)?;
    let result = out.get("result").cloned().unwrap_or(Value::Null);
    let list: Vec<Value> = match result.get("blocks") {
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(err("invalid_view", "blocks must be an array")),
        None if result.is_object() => vec![result.clone()],
        None => {
            return Err(err(
                "invalid_view",
                "the action returned no JSON object (no blocks to render)",
            ));
        }
    };
    let mut blocks = vec![];
    let mut rejected = vec![];
    for (i, b) in list.iter().enumerate() {
        if i >= MAX_BLOCKS {
            rejected.push(json!({"index": i, "reason": format!("more than {MAX_BLOCKS} blocks")}));
            break;
        }
        match normalize(b) {
            Ok(v) => blocks.push(v),
            Err(e) => rejected.push(json!({"index": i, "reason": e})),
        }
    }
    Ok(
        json!({"action": action, "blocks": blocks, "rejected": rejected,
        "executes_in_client": false}),
    )
}

/// Control characters (except newline and tab) become spaces; length is bounded on a char edge.
fn text(s: &str, max: usize, at: &str) -> Result<String, String> {
    if s.len() > max {
        return Err(format!("{at}: text exceeds {max} bytes"));
    }
    Ok(s.chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect())
}

fn depth_ok(v: &Value, d: usize) -> bool {
    d <= MAX_DEPTH
        && match v {
            Value::Array(a) => a.iter().all(|x| depth_ok(x, d + 1)),
            Value::Object(o) => o.values().all(|x| depth_ok(x, d + 1)),
            _ => true,
        }
}

fn clean_json(v: &Value, at: &str, budget: &mut usize) -> Result<Value, String> {
    *budget = budget
        .checked_sub(1)
        .ok_or_else(|| format!("{at}: too many values"))?;
    Ok(match v {
        Value::String(s) => Value::String(text(s, MAX_CELL, at)?),
        Value::Array(a) => Value::Array(
            a.iter()
                .enumerate()
                .map(|(i, x)| clean_json(x, &format!("{at}[{i}]"), budget))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    Ok((
                        text(k, 256, at)?,
                        clean_json(x, &format!("{at}.{k}"), budget)?,
                    ))
                })
                .collect::<Result<_, String>>()?,
        ),
        other => other.clone(),
    })
}

/// A scalar table cell: string, number, bool or null; anything nested is refused.
fn cell(v: &Value, at: &str) -> Result<Value, String> {
    match v {
        Value::String(s) => Ok(Value::String(text(s, MAX_CELL, at)?)),
        Value::Number(_) | Value::Bool(_) | Value::Null => Ok(v.clone()),
        _ => Err(format!(
            "{at}: cells are strings, numbers, booleans or null"
        )),
    }
}

/// Validates an untrusted view and returns its normalized form (only known fields survive).
pub fn normalize(v: &Value) -> Result<Value, String> {
    let kind = v
        .get("kind")
        .and_then(Value::as_str)
        .ok_or("kind: required")?;
    let title = match v.get("title") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) => json!(text(s, 256, "title")?),
        Some(_) => return Err("title: must be a string".into()),
    };
    let mut out = match kind {
        "json" => {
            let d = v.get("data").ok_or("data: required")?;
            if !depth_ok(d, 0) {
                return Err(format!("data: nesting deeper than {MAX_DEPTH}"));
            }
            if d.to_string().len() > MAX_INPUT {
                return Err(format!("data: larger than {MAX_INPUT} bytes"));
            }
            json!({"kind": "json", "data": clean_json(d, "data", &mut 100_000)?})
        }
        "table" => {
            let cols = v
                .get("columns")
                .and_then(Value::as_array)
                .ok_or("columns: array required")?;
            if cols.is_empty() || cols.len() > MAX_COLS {
                return Err(format!("columns: 1..={MAX_COLS} required"));
            }
            let cols: Vec<Value> = cols
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    c.as_str()
                        .ok_or(format!("columns[{i}]: must be a string"))
                        .and_then(|s| text(s, 256, &format!("columns[{i}]")))
                        .map(Value::String)
                })
                .collect::<Result<_, _>>()?;
            let rows = v
                .get("rows")
                .and_then(Value::as_array)
                .ok_or("rows: array required")?;
            if rows.len() > MAX_ROWS {
                return Err(format!("rows: more than {MAX_ROWS}"));
            }
            let rows: Vec<Value> = rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let r = r.as_array().ok_or(format!("rows[{i}]: must be an array"))?;
                    if r.len() != cols.len() {
                        return Err(format!(
                            "rows[{i}]: {} cells, {} columns",
                            r.len(),
                            cols.len()
                        ));
                    }
                    r.iter()
                        .enumerate()
                        .map(|(j, c)| cell(c, &format!("rows[{i}][{j}]")))
                        .collect::<Result<Vec<_>, _>>()
                        .map(Value::Array)
                })
                .collect::<Result<_, _>>()?;
            json!({"kind": "table", "columns": cols, "rows": rows})
        }
        "diff" => {
            let files = v
                .get("files")
                .and_then(Value::as_array)
                .ok_or("files: array required")?;
            if files.len() > MAX_FILES {
                return Err(format!("files: more than {MAX_FILES}"));
            }
            let mut lines = 0usize;
            let mut out = vec![];
            for (i, f) in files.iter().enumerate() {
                let path = f
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or(format!("files[{i}].path: required"))?;
                let mut hunks = vec![];
                for (j, h) in f
                    .get("hunks")
                    .and_then(Value::as_array)
                    .ok_or(format!("files[{i}].hunks: array required"))?
                    .iter()
                    .enumerate()
                {
                    let at = format!("files[{i}].hunks[{j}]");
                    let header = text(
                        h.get("header").and_then(Value::as_str).unwrap_or(""),
                        512,
                        &at,
                    )?;
                    let mut ls = vec![];
                    for (k, l) in h
                        .get("lines")
                        .and_then(Value::as_array)
                        .ok_or(format!("{at}.lines: array required"))?
                        .iter()
                        .enumerate()
                    {
                        lines += 1;
                        if lines > MAX_DIFF_LINES {
                            return Err(format!("diff: more than {MAX_DIFF_LINES} lines"));
                        }
                        let op = l.get("op").and_then(Value::as_str).unwrap_or("");
                        if !matches!(op, "+" | "-" | " ") {
                            return Err(format!("{at}.lines[{k}].op: must be '+', '-' or ' '"));
                        }
                        let t = l.get("text").and_then(Value::as_str).unwrap_or("");
                        ls.push(json!({"op": op, "text": text(t, MAX_CELL, &format!("{at}.lines[{k}]"))?}));
                    }
                    hunks.push(json!({"header": header, "lines": ls}));
                }
                out.push(
                    json!({"path": text(path, 1024, &format!("files[{i}].path"))?, "hunks": hunks}),
                );
            }
            json!({"kind": "diff", "files": out})
        }
        "artifact" => {
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .ok_or("id: artifact id required")?;
            let mut o = json!({"kind": "artifact", "id": text(id, 128, "id")?});
            if let Some(s) = v.get("sha256") {
                let s = s.as_str().ok_or("sha256: must be a string")?;
                if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err("sha256: 64 hex characters".into());
                }
                o["sha256"] = json!(s.to_ascii_lowercase());
            }
            for k in ["name", "media_type"] {
                if let Some(s) = v.get(k) {
                    o[k] = json!(text(
                        s.as_str().ok_or(format!("{k}: must be a string"))?,
                        256,
                        k
                    )?);
                }
            }
            if let Some(b) = v.get("bytes") {
                o["bytes"] = json!(b.as_u64().ok_or("bytes: must be a non-negative integer")?);
            }
            o
        }
        other => return Err(format!("kind: {other:?} is not one of {KINDS:?}")),
    };
    if !title.is_null() {
        out["title"] = title;
    }
    Ok(out)
}

fn from_text(kind: &str, raw: &str) -> Result<Value, String> {
    match kind {
        "json" => {
            let d: Value = serde_json::from_str(raw).map_err(|e| format!("not JSON: {e}"))?;
            normalize(&json!({"kind": "json", "data": d}))
        }
        "table" => {
            let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
            let head = lines.next().ok_or("table: no header line")?;
            let sep = if head.contains('\t') { '\t' } else { ',' };
            let split = |l: &str| -> Vec<Value> { l.split(sep).map(|c| json!(c.trim())).collect() };
            let columns = split(head);
            let rows: Vec<Value> = lines.map(|l| Value::Array(split(l))).collect();
            normalize(&json!({"kind": "table", "columns": columns, "rows": rows}))
        }
        "diff" => normalize(&parse_diff(raw)?),
        other => Err(format!("kind: {other:?} cannot be derived from text")),
    }
}

/// Parses a unified diff into files, hunks and lines. Headers (`diff`, `index`, `---`, `+++`)
/// only name files; a `+++ b/x` line outside a hunk is a header, inside a hunk it is content.
type Hunk = (String, Vec<Value>);

fn parse_diff(raw: &str) -> Result<Value, String> {
    let mut files: Vec<(String, Vec<Hunk>)> = vec![];
    let mut in_hunk = false;
    for l in raw.lines() {
        if !in_hunk || l.starts_with("diff --git ") {
            if let Some(rest) = l.strip_prefix("+++ ") {
                let p = rest.split('\t').next().unwrap_or(rest);
                let p = p.strip_prefix("b/").unwrap_or(p);
                if let Some(f) = files.last_mut().filter(|f| f.1.is_empty()) {
                    f.0 = p.to_string();
                } else {
                    files.push((p.to_string(), vec![]));
                }
                in_hunk = false;
                continue;
            }
            if let Some(rest) = l.strip_prefix("diff --git ") {
                let p = rest.rsplit_once(" b/").map(|x| x.1).unwrap_or(rest);
                files.push((p.to_string(), vec![]));
                in_hunk = false;
                continue;
            }
        }
        if l.starts_with("@@") {
            let f = files
                .last_mut()
                .ok_or("diff: hunk before any file header")?;
            f.1.push((l.to_string(), vec![]));
            in_hunk = true;
            continue;
        }
        if in_hunk {
            let (op, t) = match l.chars().next() {
                Some('+') => ("+", &l[1..]),
                Some('-') => ("-", &l[1..]),
                Some(' ') => (" ", &l[1..]),
                None => (" ", ""),
                Some('\\') => continue, // "\ No newline at end of file"
                _ => return Err("diff: a hunk line must start with '+', '-' or ' '".into()),
            };
            if let Some(h) = files.last_mut().and_then(|f| f.1.last_mut()) {
                h.1.push(json!({"op": op, "text": t}));
            }
        }
    }
    if files.is_empty() {
        return Err("diff: no file headers found".into());
    }
    Ok(
        json!({"kind": "diff", "files": files.into_iter().map(|(p, hs)| json!({
        "path": p, "hunks": hs.into_iter().map(|(h, ls)| json!({"header": h, "lines": ls})).collect::<Vec<_>>()})).collect::<Vec<_>>()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_are_validated_and_cleaned() {
        let v = normalize(&json!({"kind":"table","columns":["a","b"],"rows":[["x\u{1b}[31m",1],["y",null]],"title":"t","evil":"dropped"})).unwrap();
        assert_eq!(v["rows"][0][0], "x [31m");
        assert!(v.get("evil").is_none());
        assert!(normalize(&json!({"kind":"table","columns":["a"],"rows":[["x","y"]]})).is_err());
        assert!(normalize(&json!({"kind":"table","columns":["a"],"rows":[[["nested"]]]})).is_err());
        assert!(normalize(&json!({"kind":"script","code":"x"})).is_err());
        assert!(normalize(&json!({"kind":"artifact","id":"a1","sha256":"zz"})).is_err());
        let deep = (0..40).fold(json!(1), |a, _| json!([a]));
        assert!(normalize(&json!({"kind":"json","data":deep})).is_err());
    }

    #[test]
    fn diff_parses_headers_and_content_lines() {
        let d = "diff --git a/f b/f\nindex 1..2\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n+++ b/odd\n";
        let v = from_text("diff", d).unwrap();
        let ls = &v["files"][0]["hunks"][0]["lines"];
        assert_eq!(v["files"][0]["path"], "f");
        assert_eq!(
            ls.as_array().unwrap().len(),
            4,
            "'+++ b/odd' inside a hunk is content"
        );
        assert!(from_text("diff", "not a diff").is_err());
    }

    #[test]
    fn json_and_table_text_become_views() {
        assert_eq!(
            from_text("json", "{\"a\":[1,2]}").unwrap()["data"]["a"][1],
            2
        );
        let t = from_text("table", "n,v\na,1\nb,2\n").unwrap();
        assert_eq!(t["rows"].as_array().unwrap().len(), 2);
        assert!(from_text("json", "{").is_err());
    }
}
