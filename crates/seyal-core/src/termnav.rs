//! Finding text and prompts in a terminal's history (CORE-025, CORE-026): typed actions over the
//! engine's search and the shell's prompt marks, so every client moves through history the same
//! way and nothing is sent to the program.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    engine::api::Scroll,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
};

pub(crate) mod command_results;

const MAX_MATCHES: usize = 10_000;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "session.find",
        description: "Find text in history and screen: the match count and the next or previous match from where you are; reveal:true scrolls the view to it, otherwise selection and scroll are left alone",
        scope: "read",
        params: "{session, query, case_sensitive?, direction?:next|previous, current?, reveal?, limit?}",
    },
    ActionSpec {
        name: "session.prompts",
        description: "Prompts the shell reported (with exit status); available is false when the shell does not report them",
        scope: "read",
        params: "{session}",
    },
    ActionSpec {
        name: "session.prompt_jump",
        description: "Scroll to the previous or next prompt; past the last one, back to the live screen. Nothing is sent to the program",
        scope: "input",
        params: "{session, direction:previous|next}",
    },
    ActionSpec {
        name: "pane.multi_search",
        description: "Search the selected, visible panes together: matches per pane in layout order and the total",
        scope: "read",
        params: "{query, case_sensitive?}",
    },
    ActionSpec {
        name: "pane.multi_copy",
        description: "Collect the lines that match in the selected, visible panes, in layout order, as text, markdown or json; copy:true also puts it on the local clipboard",
        scope: "input",
        params: "{query, case_sensitive?, format?:text|markdown|json, copy?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

#[derive(Deserialize)]
struct A {
    session: String,
    query: Option<String>,
    #[serde(default)]
    case_sensitive: bool,
    direction: Option<String>,
    current: Option<i64>,
    #[serde(default)]
    reveal: bool,
    limit: Option<usize>,
}

/// A pane, its session and the lines (index, text) that matched.
type PaneMatches = (String, String, Vec<(usize, String)>);

const MULTI_LINES: usize = 500;
const MULTI_BYTES: usize = 1 << 20;

#[derive(Deserialize)]
struct Multi {
    query: String,
    #[serde(default)]
    case_sensitive: bool,
    format: Option<String>,
    #[serde(default)]
    copy: bool,
}

impl Runtime {
    /// Matching lines per selected visible pane, in layout order: (pane, session, lines).
    fn multi_matches(&self, a: &Multi) -> Result<Vec<PaneMatches>, crate::proto::ErrorBody> {
        if a.query.is_empty() || a.query.chars().count() > 256 {
            return Err(err("invalid_params", "query is 1..=256 characters"));
        }
        let panes = self
            .model
            .locked()
            .selected_visible_panes()
            .map_err(|e| err("invalid_state", format!("{e:?}")))?;
        let fold = |t: &str| {
            if a.case_sensitive {
                t.to_string()
            } else {
                t.to_lowercase()
            }
        };
        let q = fold(&a.query);
        let mut out = Vec::new();
        for pane in panes {
            let session = self
                .model
                .locked()
                .panes
                .iter()
                .find(|p| p.id == pane)
                .map(|p| p.session.clone());
            let Some(session) = session else { continue };
            let Ok(s) = self.get(&session) else { continue };
            let text = s
                .history_text(0, 10_000_000, false, false)?
                .map(|t| t.0)
                .unwrap_or_default();
            let lines: Vec<(usize, String)> = text
                .lines()
                .enumerate()
                .filter(|(_, l)| fold(l).contains(&q))
                .map(|(i, l)| (i, l.chars().filter(|c| !c.is_control()).collect::<String>()))
                .take(MULTI_LINES)
                .collect();
            out.push((pane, session, lines));
        }
        Ok(out)
    }

    fn multi_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        let a: Multi = params(p)?;
        let found = self.multi_matches(&a)?;
        if m == "pane.multi_search" {
            let total: usize = found.iter().map(|f| f.2.len()).sum();
            return Ok(
                json!({"query": a.query, "total": total, "panes": found.iter()
                .map(|(pane, session, l)| json!({"pane": pane, "session": session, "matches": l.len()})).collect::<Vec<_>>()}),
            );
        }
        let hits: Vec<_> = found.iter().filter(|f| !f.2.is_empty()).collect();
        let format = a.format.as_deref().unwrap_or("text");
        let mut text = match format {
            "text" => hits.iter().flat_map(|(_, _, l)| l.iter().map(|x| x.1.clone())).collect::<Vec<_>>().join("\n"),
            "markdown" => hits
                .iter()
                .map(|(pane, _, l)| format!("### {pane}\n```\n{}\n```\n", l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("\n")))
                .collect::<Vec<_>>()
                .join("\n"),
            "json" => serde_json::to_string(
                &hits
                    .iter()
                    .map(|(pane, session, l)| json!({"pane": pane, "session": session,
                        "matches": l.iter().map(|x| json!({"line": x.0, "text": x.1})).collect::<Vec<_>>()}))
                    .collect::<Vec<_>>(),
            )
            .unwrap_or_default(),
            _ => return Err(err("invalid_params", "format is text, markdown or json")),
        };
        let truncated = text.len() > MULTI_BYTES;
        if truncated {
            let mut e = MULTI_BYTES;
            while !text.is_char_boundary(e) {
                e -= 1;
            }
            text.truncate(e);
        }
        if a.copy && !text.is_empty() {
            self.clipboard_apply(&text, false, None)?;
        }
        Ok(
            json!({"format": format, "text": text, "panes": hits.len(), "truncated": truncated, "copied": a.copy && !text.is_empty()}),
        )
    }

    pub(crate) fn termnav_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        if m.starts_with("pane.multi_") {
            return self.multi_call(m, p);
        }
        let a: A = params(p)?;
        let s = self.get(&a.session)?;
        match m {
            "session.find" => {
                let q = a
                    .query
                    .ok_or_else(|| err("invalid_params", "missing query"))?;
                if q.is_empty() || q.chars().count() > 256 {
                    return Err(err("invalid_params", "query is 1..=256 characters"));
                }
                let limit = a.limit.unwrap_or(MAX_MATCHES).clamp(1, MAX_MATCHES);
                let found = s.search(&q, a.case_sensitive, limit)?;
                let snap = s.snapshot();
                let bar = snap.screen.scroll;
                let rows = snap.screen.rows.len() as i64;
                let top = bar.history as i64 - bar.offset as i64;
                if found.is_empty() {
                    return Ok(
                        json!({"matches": 0, "index": null, "match": null, "truncated": false}),
                    );
                }
                let n = found.len() as i64;
                let back = a.direction.as_deref() == Some("previous");
                if !back && a.direction.as_deref().is_some_and(|d| d != "next") {
                    return Err(err("invalid_params", "direction is next or previous"));
                }
                // From `current`, else from what is on screen: the first match at or below the
                // top row going forward, the last above the bottom going back.
                let idx = match a.current {
                    Some(c) if (0..n).contains(&c) => {
                        if back {
                            (c - 1).rem_euclid(n)
                        } else {
                            (c + 1).rem_euclid(n)
                        }
                    }
                    Some(_) => return Err(err("invalid_params", "current is not a match index")),
                    None if back => found
                        .iter()
                        .rposition(|m| (m.line as i64) < top + rows)
                        .map_or(n - 1, |i| i as i64),
                    None => found
                        .iter()
                        .position(|m| (m.line as i64) >= top)
                        .map_or(0, |i| i as i64),
                };
                let hit = found[idx as usize];
                let mut shown_top = top;
                if a.reveal {
                    let line = hit.line as i64;
                    let delta = if line < top {
                        line - top
                    } else if line >= top + rows {
                        line - (top + rows - 1)
                    } else {
                        0
                    };
                    if delta != 0 {
                        s.scroll(Scroll::Lines(delta.clamp(-1_000_000, 1_000_000) as i32));
                        shown_top = top + delta;
                    }
                }
                let row = hit.line as i64 - shown_top;
                Ok(
                    json!({"matches": n, "index": idx, "truncated": found.len() >= limit,
                    "match": {"line": hit.line, "start": hit.start, "len": hit.len},
                    "viewport_row": (0..rows).contains(&row).then_some(row), "revealed": a.reveal}),
                )
            }
            "session.prompts" => {
                let screen = s.snapshot().screen;
                let available = !screen.marks.is_empty()
                    || screen.commands_finished > 0
                    || screen.last_exit.is_some();
                Ok(
                    json!({"available": available, "last_exit": screen.last_exit, "commands_finished": screen.commands_finished,
                    "cwd": screen.cwd,
                    "prompts": screen.marks.iter().map(|m| json!({"row": m.row, "exit": m.exit})).collect::<Vec<_>>()}),
                )
            }
            _ => {
                let dir = match a.direction.as_deref() {
                    Some("previous") => -1,
                    Some("next") => 1,
                    _ => return Err(err("invalid_params", "direction is previous or next")),
                };
                Ok(json!({"moved": s.jump_prompt(dir)?}))
            }
        }
    }
}
