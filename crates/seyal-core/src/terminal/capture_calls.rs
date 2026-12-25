//! Session run/clear/reset and the capture actions.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::sync::LockExt;
use crate::{
    runtime::{CallResult, Runtime, err, need, screen_text},
    terminal::{capture, image},
};

impl Runtime {
    pub(crate) fn session_run(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = need(p, "session")?;
        let cmd = need(p, "command")?;
        if cmd.is_empty() || cmd.chars().any(|c| c.is_control() && c != '\t') {
            return Err(err(
                "invalid_params",
                "command must be one line without control characters; use session.send_text for raw input or session.paste for blocks",
            ));
        }
        let s = self.get(id)?;
        let timeout = crate::pool::wait(p["timeout_ms"].as_u64(), 30_000);
        let quiet = Duration::from_millis(p["quiet_ms"].as_u64().unwrap_or(600).clamp(50, 10_000));
        let before = s.snapshot();
        let marks = before.screen.commands_finished > 0 || !before.screen.marks.is_empty();
        let done0 = before.screen.commands_finished;
        let line = format!("{cmd}\r").into_bytes();
        self.note_session_input(id, &line, false);
        s.write_raw(line);
        let end = Instant::now() + timeout;
        let mut last_gen = before.generation;
        let mut last_change = Instant::now();
        loop {
            let snap = s.snapshot();
            if snap.generation != last_gen {
                last_gen = snap.generation;
                last_change = Instant::now();
            }
            let (completion, finished) = if marks && snap.screen.commands_finished > done0 {
                ("mark", true)
            } else if snap.exited {
                ("exited", true)
            } else if !marks
                && snap.generation > before.generation
                && last_change.elapsed() >= quiet
            {
                ("quiet", true)
            } else {
                ("", false)
            };
            let timed_out = !finished && Instant::now() >= end;
            if finished || timed_out {
                let mut out = screen_text(&snap.screen);
                out = tail_at_boundary(out, 64 * 1024);
                return Ok(json!({"mode": "submit", "submitted": true, "command": cmd,
                    "completion": if timed_out { "timeout" } else { completion }, "timed_out": timed_out,
                    "exit": if completion == "mark" { json!(snap.screen.last_exit) } else { Value::Null },
                    "exit_source": if completion == "mark" { "shell integration (observed)" } else { "unknown: no shell integration mark" },
                    "generation": snap.generation, "output": out}));
            }
            s.wait_change(snap.generation, Duration::from_millis(50));
        }
    }

    pub(crate) fn clear_reset(self: &Arc<Self>, m: &str, p: &Value) -> CallResult {
        let s = self.get(need(p, "session")?)?;
        let confirm = p["confirm"].as_bool().unwrap_or(false);
        let before = s.snapshot().generation;
        let (what, bytes): (&str, &[u8]) = if m == "session.reset" {
            if !confirm {
                return Ok(
                    json!({"done": false, "needs_confirm": true, "effect": "resets terminal modes, colors, screen and scrollback; the program keeps running"}),
                );
            }
            ("reset", b"\x1bc")
        } else if p["scrollback"].as_bool().unwrap_or(false) {
            if !confirm {
                return Ok(
                    json!({"done": false, "needs_confirm": true, "effect": "erases the scrollback history"}),
                );
            }
            ("clear_with_scrollback", b"\x1b[H\x1b[2J\x1b[3J")
        } else {
            ("clear", b"\x1b[H\x1b[2J")
        };
        s.inject_output(bytes.to_vec());
        s.wait_change(before, Duration::from_millis(1000));
        Ok(json!({"done": true, "action": what, "program_untouched": true}))
    }

    // ---- capture -----------------------------------------------------------------------------

    pub(crate) fn capture_call(self: &Arc<Self>, m: &str, p: &Value) -> CallResult {
        match m {
            "pane.capture" => {
                let session = self.get(need(p, "session")?)?;
                let snap = session.snapshot();
                let max = (p["max_bytes"]
                    .as_u64()
                    .unwrap_or(capture::DEFAULT_MAX as u64) as usize)
                    .min(capture::HARD_MAX);
                let fmt = p["format"].as_str().unwrap_or("plain");
                let scope = p["scope"].as_str().unwrap_or("visible");
                let unwrap = p["unwrap"].as_bool().unwrap_or(false);
                if !matches!(fmt, "plain" | "ansi" | "html" | "svg" | "png") {
                    return Err(err(
                        "invalid_params",
                        format!("format {fmt}: use plain, ansi, html, svg or png"),
                    ));
                }
                if fmt == "png" {
                    if scope != "visible" || unwrap {
                        return Err(err("invalid_params", "png is the visible viewport only"));
                    }
                    let bytes = image::png(&snap.screen).map_err(|e| err("too_large", e))?;
                    if bytes.len() > max {
                        return Err(err(
                            "too_large",
                            format!("png is {} bytes, over max_bytes {max}", bytes.len()),
                        ));
                    }
                    return Ok(
                        json!({"format": "png", "mime": "image/png", "encoding": "base64", "data": crate::work::b64_encode(&bytes),
                        "bytes": bytes.len(), "truncated": false, "generation": snap.generation, "cols": snap.screen.cols,
                        "rows": snap.screen.rows.len(), "scope": "visible viewport",
                        "limits": "png draws ASCII with a built-in bitmap font (other characters as boxes); use svg or text for exact glyphs; scrollbar and images are not drawn"}),
                    );
                }
                let (mut text, scope_note, lines_total) = match scope {
                    "visible" => {
                        if unwrap {
                            return Err(err(
                                "invalid_params",
                                "unwrap needs scope recent or all (the viewport has no wrap information)",
                            ));
                        }
                        let t = match fmt {
                            "ansi" => capture::ansi(&snap.screen),
                            "html" => capture::html(&snap.screen),
                            "svg" => image::svg(&snap.screen),
                            _ => screen_text(&snap.screen),
                        };
                        (t, "visible viewport", snap.screen.rows.len() as u64)
                    }
                    "recent" | "all" => {
                        if !matches!(fmt, "plain" | "ansi") {
                            return Err(err(
                                "invalid_params",
                                "history is captured as plain or ansi text; html, svg and png are for the viewport",
                            ));
                        }
                        let count = if scope == "recent" {
                            p["lines"].as_u64().unwrap_or(100).clamp(1, 100_000) as usize
                        } else {
                            10_000_000
                        };
                        let (t, total) = session
                            .history_text(0, count, fmt == "ansi", unwrap)?
                            .ok_or_else(|| err("invalid_state", "the terminal did not answer"))?;
                        let mut t = t;
                        if !t.ends_with('\n') {
                            t.push('\n');
                        }
                        (
                            t,
                            if scope == "recent" {
                                "recent lines"
                            } else {
                                "all history and screen"
                            },
                            total,
                        )
                    }
                    other => {
                        return Err(err(
                            "invalid_params",
                            format!("scope {other}: use visible, recent or all"),
                        ));
                    }
                };
                // Too much: keep the end, which is the newest (the viewport keeps its start).
                let truncated = text.len() > max;
                if truncated {
                    if scope == "visible" {
                        let mut e = max;
                        while !text.is_char_boundary(e) {
                            e -= 1;
                        }
                        text.truncate(e);
                    } else {
                        let mut b = text.len() - max;
                        while !text.is_char_boundary(b) {
                            b += 1;
                        }
                        text = text.split_off(b);
                    }
                }
                Ok(
                    json!({"format": fmt, "text": text, "truncated": truncated, "generation": snap.generation, "cols": snap.screen.cols,
                    "rows": snap.screen.rows.len(), "scope": scope_note, "lines": lines_total, "unwrapped": unwrap,
                    "limits": "png exports the viewport only; output is capped at max_bytes"}),
                )
            }
            "capture.start" => {
                let id = need(p, "session")?;
                let s = self.get(id)?;
                let path = PathBuf::from(need(p, "path")?);
                if !path.is_absolute() || path.file_name().is_none() {
                    return Err(err("invalid_params", "path must be an absolute file path"));
                }
                if path.file_name().is_some_and(|n| n == capture::INDEX) {
                    return Err(err(
                        "denied",
                        "that name is the capture index; it is not a capture target",
                    ));
                }
                let path = self.authorize_write(&path)?;
                if self.session_records().captures.locked().contains_key(id) {
                    return Err(err(
                        "conflict",
                        format!("{id} is already being captured; capture.stop first"),
                    ));
                }
                let max = p["max_bytes"]
                    .as_u64()
                    .unwrap_or(8 * 1024 * 1024)
                    .clamp(1, 256 * 1024 * 1024);
                let redact = p["redact"].as_bool().unwrap_or(false);
                let dir = path.parent().map(PathBuf::from).unwrap_or_default();
                let parent = self.hold_write_parent(&dir)?;
                let pruned = match p["retention"].as_object() {
                    Some(r) => {
                        let keep = r.get("keep").and_then(|v| v.as_u64()).map(|k| k as usize);
                        let age = r.get("max_age_ms").and_then(|v| v.as_u64());
                        if keep.is_none() && age.is_none() {
                            return Err(err(
                                "invalid_params",
                                "retention needs keep and/or max_age_ms",
                            ));
                        }
                        // Leave room for the file about to be created.
                        let keep = keep.map(|k| k.saturating_sub(1));
                        self.prune_captures(&parent, &dir, keep, age)
                    }
                    None => vec![],
                };
                let name = path
                    .file_name()
                    .ok_or_else(|| err("invalid_params", "path must name a file"))?;
                let f = self
                    .open_write_held(
                        &parent,
                        &dir,
                        name,
                        if p["overwrite"].as_bool().unwrap_or(false) {
                            crate::roots::Create::Truncate
                        } else {
                            crate::roots::Create::New
                        },
                    )
                    .map_err(|e| {
                        if e.code == "conflict" {
                            err(
                                "invalid_params",
                                format!("{}: already exists", path.display()),
                            )
                        } else {
                            e
                        }
                    })?;
                use std::os::unix::fs::MetadataExt;
                let metadata = f.metadata().map_err(|e| err("io", e.to_string()))?;
                let identity = (metadata.dev(), metadata.ino());
                let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
                    err("invalid_params", "capture path must have a UTF-8 file name")
                })?;
                let held = rustix::fs::statat(&parent, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
                    .map_err(|e| err("denied", e.to_string()))?;
                if held.st_dev as u64 != identity.0 || held.st_ino != identity.1 {
                    return Err(err("denied", "capture file changed during creation"));
                }
                if let Some(n) = path.file_name().and_then(|n| n.to_str()) {
                    let r = capture::index_add(self, &parent, &dir, n, crate::agents::now_ms());
                    self.st.note_side_write("capture_index", &r);
                }
                let progress = Arc::new(Mutex::new(capture::Progress::default()));
                let (tap, writer) = capture::tap(f, max, progress.clone(), redact);
                s.set_tap(Some(tap));
                self.session_records().captures.locked().insert(
                    id.into(),
                    capture::Active {
                        path: path.clone(),
                        parent,
                        identity,
                        max,
                        redact,
                        progress,
                        writer,
                    },
                );
                self.emit(
                    "capture.started",
                    json!({"session": id, "path": path, "max_bytes": max, "redact": redact}),
                );
                let note = if redact {
                    "program output from now on, secret values masked per line on a best-effort basis; file is 0600"
                } else {
                    "raw program output (may contain secrets) from now on; file is 0600"
                };
                Ok(
                    json!({"session": id, "path": path, "max_bytes": max, "redact": redact, "pruned": pruned, "note": note}),
                )
            }
            "capture.stop" => {
                let id = need(p, "session")?;
                let a = self
                    .session_records()
                    .captures
                    .locked()
                    .remove(id)
                    .ok_or_else(|| err("not_found", format!("{id} is not being captured")))?;
                if let Ok(s) = self.get(id) {
                    s.set_tap(None);
                }
                a.writer.locked().finish();
                let (bytes, truncated) = {
                    let g = a.progress.locked();
                    (g.bytes, g.truncated)
                };
                let deleted = p["delete"].as_bool().unwrap_or(false)
                    && a.path.file_name().is_some_and(|name| {
                        self.unlink_held(&a.parent, &name.to_string_lossy(), a.identity)
                    });
                self.emit("capture.stopped", json!({"session": id, "bytes": bytes}));
                Ok(
                    json!({"session": id, "bytes": bytes, "truncated": truncated, "deleted": deleted}),
                )
            }
            "capture.prune" => {
                let dir = PathBuf::from(need(p, "dir")?);
                if !dir.is_absolute() {
                    return Err(err("invalid_params", "dir must be absolute"));
                }
                let keep = p["keep"].as_u64().map(|k| k as usize);
                let age = p["max_age_ms"].as_u64();
                if keep.is_none() && age.is_none() {
                    return Err(err("invalid_params", "give keep and/or max_age_ms"));
                }
                // The directory must be inside the authorized roots (same rule as writing there).
                let dir = self
                    .authorize_write(&dir.join("x"))?
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_default();
                let parent = self.hold_write_parent(&dir)?;
                if p["confirm"] != true {
                    let active: Vec<PathBuf> = self
                        .session_records()
                        .captures
                        .locked()
                        .values()
                        .map(|a| a.path.clone())
                        .collect();
                    let would = capture::expired(
                        self,
                        &parent,
                        &dir,
                        keep,
                        age,
                        crate::agents::now_ms(),
                        &active,
                    );
                    return Ok(
                        json!({"dir": dir, "deleted": [], "would_delete": would, "needs": "repeat with confirm:true"}),
                    );
                }
                let gone = self.prune_captures(&parent, &dir, keep, age);
                Ok(json!({"dir": dir, "deleted": gone}))
            }
            _ => {
                let c = self.session_records().captures.locked();
                Ok(json!(c.iter().map(|(s, a)| {
                    let g = a.progress.locked();
                    json!({"session": s, "path": a.path, "bytes": g.bytes, "max_bytes": a.max, "redact": a.redact, "truncated": g.truncated, "error": g.failed})
                }).collect::<Vec<_>>()))
            }
        }
    }

    /// Deletes expired capture files in `dir` (never one being written); returns their names.
    fn prune_captures(
        &self,
        parent: &std::fs::File,
        dir: &std::path::Path,
        keep: Option<usize>,
        age: Option<u64>,
    ) -> Vec<String> {
        let active: Vec<PathBuf> = self
            .session_records()
            .captures
            .locked()
            .values()
            .map(|a| a.path.clone())
            .collect();
        let names = capture::expired(
            self,
            parent,
            dir,
            keep,
            age,
            crate::agents::now_ms(),
            &active,
        );
        let (gone, r) = capture::remove(self, parent, dir, &names);
        self.st.note_side_write("capture_index", &r);
        gone
    }

    // ---- tape --------------------------------------------------------------------------------
}

/// The last `max` bytes of `text`, starting on a character boundary (HNA-05).
fn tail_at_boundary(text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut cut = text.len() - max;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    text[cut..].to_string()
}

#[cfg(test)]
mod tail_tests {
    use super::tail_at_boundary;

    #[test]
    fn the_cut_never_splits_a_character() {
        let text = "é".repeat(40_000); // 2 bytes each: the 64 KiB cut can land mid-character
        for extra in 0..3 {
            let t = format!("{}{}", "a".repeat(extra), text);
            let cut = tail_at_boundary(t, 64 * 1024 + 1);
            assert!(cut.len() <= 64 * 1024 + 1 && cut.chars().all(|c| c == 'é' || c == 'a'));
        }
    }
}
