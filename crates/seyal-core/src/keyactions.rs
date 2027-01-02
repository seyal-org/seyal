//! Actions behind the everyday keys (keys and mouse): font zoom, broadcast for a whole
//! tab, scrolling by line/page/end, and jumping to the agent that wants a person. A client binds
//! keys to these; nothing here is UI-only, so a script or agent can do the same.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

mod broadcast;

use crate::{
    engine::api::Scroll,
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
    sync::LockExt,
};

const FONT_MIN: i64 = 6;
const FONT_MAX: i64 = 72;
const FONT_DEFAULT: i64 = 14;

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "font.adjust",
        description: "Make the terminal font one point larger or smaller, or back to the default size; the term.font_size setting is changed and persisted, so every window follows",
        scope: "control",
        params: "{step:in|out|reset}",
    },
    ActionSpec {
        name: "tab.broadcast",
        description: "Send typed input to every pane of a tab (the shown one by default): on:true/false, or omit on to toggle. Uses the same membership as pane.multifocus",
        scope: "control",
        params: "{tab?, on?, confirm?:bool, review?:object}",
    },
    ActionSpec {
        name: "session.scroll",
        description: "Scroll a terminal's view by lines or pages (negative is up, towards older output) or to the top or bottom of its history. Nothing is sent to the program",
        scope: "input",
        params: "{session, lines?, pages?, to?:top|bottom}",
    },
    ActionSpec {
        name: "session.link_at",
        description: "The link under a cell in terminal output: OSC 8, inline Markdown, or a plain address. Returns its cell spans, the http, https or local file destination when available, or the reason it is unavailable. Nothing is opened",
        scope: "read",
        params: "{session, x, y}",
    },
    ActionSpec {
        name: "session.foreground",
        description: "The program running in front of a session's shell: running is true and name is its command when something other than the shell holds the terminal, false at the prompt (or when the system cannot say); front names the program in front even when it is the pane's first process",
        scope: "read",
        params: "{session}",
    },
    ActionSpec {
        name: "session.click_cursor",
        description: "Move the shell's text cursor to a cell of its command line by sending cursor keys, counting characters (wide ones, tabs, wrapped rows). Needs the shell's prompt marks and no program asking for the mouse; otherwise moved is 0 and nothing is sent. Controlled by terminal.click_to_move_cursor",
        scope: "input",
        params: "{session, x, y}",
    },
    ActionSpec {
        name: "help.keys",
        description: "Show the list of keys in the window the key was pressed in. Only a window can do this, so a call from a script or an agent is refused",
        scope: "control",
        params: "{}",
    },
    ActionSpec {
        name: "window.close",
        description: "Close the window the key was pressed in; the terminals stay in the service. Only a window can do this, so a call from a script or an agent is refused",
        scope: "control",
        params: "{}",
    },
    ActionSpec {
        name: "attention.jump",
        description: "Show and focus the pane of the next agent that is blocked, or of the next pane with a pending request for a person (after the focused one), switching to its tab and workspace; jumped is false when none waits",
        scope: "control",
        params: "{}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Zoom {
    step: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    session: String,
    x: u16,
    y: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scrolling {
    session: String,
    lines: Option<i32>,
    pages: Option<i32>,
    to: Option<String>,
}

/// The next font size for a zoom step; always within the setting's range.
pub(crate) fn zoomed_size(current: i64, step: &str) -> Result<i64, ErrorBody> {
    Ok(match step {
        "in" => current + 1,
        "out" => current - 1,
        "reset" => FONT_DEFAULT,
        _ => return Err(err("invalid_params", "step is in, out or reset")),
    }
    .clamp(FONT_MIN, FONT_MAX))
}

/// The scroll a request asks for: exactly one of lines, pages or to.
fn scroll_of(a: &Scrolling) -> Result<Scroll, ErrorBody> {
    match (a.lines, a.pages, a.to.as_deref()) {
        (Some(n), None, None) => Ok(Scroll::Lines(n.clamp(-1_000_000, 1_000_000))),
        (None, Some(n), None) => Ok(Scroll::Pages(n.clamp(-10_000, 10_000))),
        (None, None, Some("top")) => Ok(Scroll::Top),
        (None, None, Some("bottom")) => Ok(Scroll::Bottom),
        _ => Err(err(
            "invalid_params",
            "give exactly one of lines, pages or to (top|bottom)",
        )),
    }
}

/// What waits for a person, in order: blocked agents, then panes with a pending request that no
/// listed agent already covers. Each entry names its `pane` and, for an agent, its `agent`.
pub(crate) fn waiting_targets(agents: &[Value], requests: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = agents
        .iter()
        .filter(|a| a["state"] == "blocked" && crate::agent::view_pane(a).is_some())
        .map(|a| json!({"agent": a["agent"], "pane": crate::agent::view_pane(a)}))
        .collect();
    for r in requests.iter().filter(|r| r["status"] == "pending") {
        let pane = r["review"]["asked_by"]["pane"]
            .as_str()
            .or_else(|| r["return_pane"].as_str());
        if let Some(pane) = pane
            && !out.iter().any(|t| t["pane"] == pane)
        {
            out.push(json!({"agent": r["agent"], "pane": pane, "request": r["id"]}));
        }
    }
    out
}

/// The target after `current_pane`, wrapping round.
pub(crate) fn next_target<'a>(
    targets: &'a [Value],
    current_pane: Option<&str>,
) -> Option<&'a Value> {
    let at = current_pane.and_then(|p| targets.iter().position(|a| a["pane"] == p));
    targets.get(at.map_or(0, |i| (i + 1) % targets.len()))
}

const MAX_LINK_CELLS: u16 = 512;

fn link_answer(url: &str, kind: &str, spans: &[Value]) -> Value {
    match crate::runtime::state::validate_link(url) {
        Ok(scheme) => {
            json!({"url": url, "kind": kind, "valid": true, "scheme": scheme, "spans": spans})
        }
        Err(reason) => {
            json!({"url": url, "kind": kind, "valid": false, "reason": reason, "spans": spans})
        }
    }
}

/// Resolve a literal local path using the pane process directory for relative references.
fn local_path(
    text: &str,
    local: bool,
    verified_cwd: impl FnOnce() -> Option<String>,
) -> Result<std::path::PathBuf, &'static str> {
    if !local && !text.starts_with('/') {
        return Err("relative links need a pane with a known local working directory");
    }
    let path = if let Some(rest) = text.strip_prefix("~/") {
        let home = std::env::var_os("HOME").ok_or("the home directory is unavailable")?;
        std::path::PathBuf::from(home).join(rest)
    } else if text.starts_with('/') {
        std::path::PathBuf::from(text)
    } else {
        let cwd = verified_cwd().ok_or("the pane's working directory is unavailable")?;
        std::path::Path::new(&cwd).join(text.strip_prefix("./").unwrap_or(text))
    };
    if !path.is_absolute() {
        return Err("the path has no absolute base");
    }
    match std::fs::metadata(&path) {
        Ok(_) => Ok(path),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                let bare = crate::runtime::strip_location(name);
                if bare != name {
                    let candidate = path.with_file_name(bare);
                    if std::fs::metadata(&candidate).is_ok() {
                        return Ok(candidate);
                    }
                }
            }
            Err("the file does not exist")
        }
        Err(_) => Err("the file is unavailable"),
    }
}

/// `file://` address for a path, percent-encoding what a link may not carry.
fn file_url(path: &std::path::Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl Runtime {
    pub(crate) fn key_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "font.adjust" => {
                let a: Zoom = params(p)?;
                // The size in use is what `font.resolve` reports: the explicit `term.font_size`
                // setting, else the terminal config's `font-size`, else the default.
                let real = self.call("font.resolve", json!({}))?["size"]
                    .as_f64()
                    .unwrap_or(FONT_DEFAULT as f64);
                let rounded = real.round() as i64;
                let current = rounded.clamp(FONT_MIN, FONT_MAX);
                let size = zoomed_size(current, &a.step)?;
                // A configured size outside the range is never moved the wrong way: a step
                // further out of range changes nothing. Reset uses the actual size, which
                // may round to the default even though the terminal is not at that size.
                if (a.step != "reset" && size == current) || real == size as f64 {
                    let real = if real == rounded as f64 {
                        json!(rounded)
                    } else {
                        json!(real)
                    };
                    return Ok(json!({"size": real, "changed": false}));
                }
                self.call(
                    "settings.set",
                    json!({"key": "term.font_size", "value": size}),
                )?;
                Ok(json!({"size": size, "changed": true}))
            }
            "tab.broadcast" => self.tab_broadcast(p),
            "session.scroll" => {
                let a: Scrolling = params(p)?;
                let scroll = scroll_of(&a)?;
                self.get(&a.session)?.scroll(scroll);
                Ok(Value::Null)
            }
            "session.foreground" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                }
                let a: A = params(p)?;
                let session = self.get(&a.session)?;
                let (busy, name) = foreground_of(&session);
                // The program in front even when it is the pane's first process (a pane started
                // directly as tmux or ssh): `running` stays about a program in front of a shell.
                let front = match (&name, session.pids()) {
                    (Some(n), _) => Some(n.clone()),
                    (None, (_, Some(front))) => command_name(front),
                    _ => None,
                };
                Ok(json!({"running": busy, "name": name, "front": front}))
            }
            "session.click_cursor" => {
                let a: Cell = params(p)?;
                let session = self.get(&a.session)?;
                let on = self.call(
                    "settings.get",
                    json!({"key": "terminal.click_to_move_cursor"}),
                )?["value"]
                    .as_bool()
                    .unwrap_or(true);
                let moved = if on { session.click_move(a.x, a.y)? } else { 0 };
                Ok(json!({"moved": moved}))
            }
            "session.link_at" => {
                let a: Cell = params(p)?;
                let session = self.get(&a.session)?;
                let screen = session.snapshot().screen;
                if let Some(url) = session.hyperlink_at(a.x, a.y)? {
                    // The cells either side that carry the same link (a stalled engine ends the
                    // walk: the span found so far is still right).
                    let same = |x: u16| {
                        session.hyperlink_at(x, a.y).ok().flatten().as_deref() == Some(&url)
                    };
                    let mut first = a.x;
                    while first > 0 && a.x - first < MAX_LINK_CELLS && same(first - 1) {
                        first -= 1;
                    }
                    let mut last = a.x;
                    while last + 1 < screen.cols && last - a.x < MAX_LINK_CELLS && same(last + 1) {
                        last += 1;
                    }
                    let spans = [json!({"x": first, "y": a.y, "len": last - first + 1})];
                    return Ok(link_answer(&url, "osc8", &spans));
                }
                for hint in crate::runtime::screen_links(&screen) {
                    let spans = hint["spans"].as_array().cloned().unwrap_or_default();
                    let under = spans.iter().any(|s| {
                        let (x, y, len) = (
                            s["x"].as_u64().unwrap_or(0),
                            s["y"].as_u64().unwrap_or(0),
                            s["len"].as_u64().unwrap_or(0),
                        );
                        y == u64::from(a.y) && (x..x + len).contains(&u64::from(a.x))
                    });
                    if !under {
                        continue;
                    }
                    let text = hint["text"].as_str().unwrap_or("");
                    let markdown = hint["source"] == "markdown";
                    match hint["kind"].as_str() {
                        Some("url") => {
                            let kind = if markdown {
                                "markdown"
                            } else if text.starts_with("file://") {
                                "file"
                            } else {
                                "url"
                            };
                            return Ok(link_answer(text, kind, &spans));
                        }
                        Some("path") => {
                            let kind = if markdown { "markdown" } else { "file" };
                            // A managed connection can have a local client process. Its
                            // directory says nothing about the files named in remote output.
                            let local = text.starts_with('/')
                                || self.st.meta.locked().get(&a.session).is_some_and(|m| {
                                    !m.off_this_machine()
                                        && m.pane_origin.is_none()
                                        && !m.typed_open
                                        && m.kube.is_none()
                                        && m.kube_job.is_none()
                                });
                            let resolved = local_path(text, local, || {
                                crate::runtime::state::verified_cwd(&session)
                            });
                            // A bare `a/b.rs` is only a guess: no such file means it is not a link.
                            if hint["source"] == "bare" && resolved.is_err() {
                                continue;
                            }
                            return Ok(match resolved {
                                Ok(path) => link_answer(&file_url(&path), kind, &spans),
                                Err(reason) => {
                                    json!({"url": null, "kind": kind, "valid": false,
                                    "scheme": "file", "reason": reason, "spans": spans})
                                }
                            });
                        }
                        _ => {}
                    }
                }
                Ok(json!({"url": null}))
            }
            "help.keys" | "window.close" => Err(err(
                "unsupported",
                "only a window does this itself: bind it to a key and press the key in a window",
            )),
            "attention.jump" => {
                let agents = self
                    .call("agent.list", json!({}))?
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let requests = self
                    .call("request.list", json!({"status": "pending"}))
                    .ok()
                    .and_then(|v| {
                        v.as_array()
                            .cloned()
                            .or_else(|| v["items"].as_array().cloned())
                    })
                    .unwrap_or_default();
                let mut targets = waiting_targets(&agents, &requests);
                let focused = self.model.locked().focused_pane();
                // Start after the focused pane, then go on round to the next: an agent that
                // cannot be shown is passed over, never a dead end.
                let first = next_target(&targets, focused.as_deref())
                    .and_then(|t| targets.iter().position(|x| x == t))
                    .unwrap_or(0);
                targets.rotate_left(first);
                let person = crate::access::acts_for_person(&crate::access::current());
                let mut hidden = false;
                for target in &targets {
                    let mut pane = target["pane"].clone();
                    let in_layout = pane
                        .as_str()
                        .is_some_and(|id| self.model.locked().panes.iter().any(|p| p.id == id));
                    if !in_layout {
                        // A hidden agent: the person's jump shows it first.
                        let shown = match target["agent"].as_str().filter(|_| person) {
                            Some(name) => self
                                .call("agent.show", json!({"agent": name}))
                                .ok()
                                .filter(|r| r["shown"] == true),
                            None => None,
                        };
                        match shown {
                            Some(r) => pane = r["pane"].clone(),
                            None => {
                                hidden = true;
                                continue;
                            }
                        }
                    }
                    // Reveal first (its tab and workspace come to the front, a zoom that hides
                    // it is undone); focusing an agent also marks it seen.
                    if self.call("pane.reveal", json!({"pane": pane})).is_err() {
                        hidden = true;
                        continue;
                    }
                    if let Some(name) = target["agent"].as_str() {
                        self.call("agent.focus", json!({"agent": name}))?;
                    }
                    return Ok(json!({"jumped": true, "agent": target["agent"], "pane": pane}));
                }
                Ok(if hidden {
                    json!({"jumped": false, "reason": "no_pane"})
                } else {
                    json!({"jumped": false})
                })
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

/// Whether something other than the shell holds a session's terminal, and its command name.
pub(crate) fn foreground_of(session: &crate::session::Session) -> (bool, Option<String>) {
    let (child, front) = session.pids();
    let busy = match (child, front) {
        (Some(child), Some(front)) => i64::from(front) != i64::from(child),
        _ => false,
    };
    (busy, front.filter(|_| busy).and_then(command_name))
}

/// The command name of a process group leader, as `ps` reports it (no path), made printable and
/// bounded: what a process calls itself is untrusted text.
pub(crate) fn command_name(pgid: i32) -> Option<String> {
    let mut c = crate::childenv::command("ps");
    c.args(["-o", "comm=", "-p", &pgid.to_string()]);
    let out = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 1 << 16).ok()?;
    if !out.success() || !out.complete {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let comm = text.trim().trim_start_matches('-');
    let base = comm.rsplit('/').next().unwrap_or(comm);
    let base = crate::activity::plain(base, crate::activity::MAX_LABEL);
    (!base.trim().is_empty()).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_stay_in_range() {
        assert_eq!(zoomed_size(14, "in").unwrap(), 15);
        assert_eq!(zoomed_size(14, "out").unwrap(), 13);
        assert_eq!(zoomed_size(72, "in").unwrap(), 72);
        assert_eq!(zoomed_size(6, "out").unwrap(), 6);
        assert!(zoomed_size(14, "sideways").is_err());
    }

    #[test]
    fn scroll_takes_exactly_one_motion() {
        let s = |lines, pages, to: Option<&str>| Scrolling {
            session: "s".into(),
            lines,
            pages,
            to: to.map(str::to_owned),
        };
        assert!(matches!(
            scroll_of(&s(Some(-3), None, None)),
            Ok(Scroll::Lines(-3))
        ));
        assert!(matches!(
            scroll_of(&s(None, Some(1), None)),
            Ok(Scroll::Pages(1))
        ));
        assert!(matches!(
            scroll_of(&s(None, None, Some("top"))),
            Ok(Scroll::Top)
        ));
        assert!(scroll_of(&s(None, None, None)).is_err());
        assert!(scroll_of(&s(Some(1), Some(1), None)).is_err());
        assert!(scroll_of(&s(None, None, Some("middle"))).is_err());
    }

    #[test]
    fn a_path_with_an_editor_location_names_the_file() {
        let dir = std::env::temp_dir().join(format!("seyal-loc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.rs");
        std::fs::write(&file, "x").unwrap();
        let base = file.display().to_string();
        for suffix in [":12", ":12:3", "#L12", "#L12-L20"] {
            let got = local_path(&format!("{base}{suffix}"), true, || None).unwrap();
            assert_eq!(got, file, "{suffix}");
        }
        for suffix in ["x:12", "#License", "#L", "#L12/details", "#L12-tail"] {
            assert!(local_path(&format!("{base}{suffix}"), true, || None).is_err());
        }
        let literal = dir.join("a.rs#L12");
        std::fs::write(&literal, "literal").unwrap();
        assert_eq!(
            local_path(literal.to_str().unwrap(), true, || None),
            Ok(literal)
        );
    }

    #[test]
    fn file_links_are_encoded_and_only_existing_paths_qualify() {
        assert_eq!(
            file_url(std::path::Path::new("/tmp/a b/é")),
            "file:///tmp/a%20b/%C3%A9"
        );
        let without_probe = || panic!("a directory probe is not needed");
        assert!(local_path("/", false, without_probe).is_ok());
        assert_eq!(
            local_path("/definitely/not/here", true, without_probe),
            Err("the file does not exist")
        );
        assert_eq!(
            local_path("./relative", false, without_probe),
            Err("relative links need a pane with a known local working directory")
        );
        assert!(local_path("relative", true, || None).is_err());
        assert!(
            local_path("Cargo.toml", true, || Some(
                env!("CARGO_MANIFEST_DIR").into()
            ))
            .is_ok()
        );
    }

    #[test]
    fn jump_goes_to_the_next_waiting_pane_and_wraps() {
        let agents = vec![
            json!({"agent":"a","pane":"p1","state":"blocked"}),
            json!({"agent":"b","pane":"p2","state":"working"}),
            json!({"agent":"c","pane":"p3","state":"blocked"}),
        ];
        let requests = vec![
            json!({"id":"r1","status":"pending","agent":"a","return_pane":"p1"}),
            json!({"id":"r2","status":"pending","agent":null,"return_pane":"p4"}),
            json!({"id":"r3","status":"answered","agent":null,"return_pane":"p5"}),
            json!({"id":"r4","status":"pending","review":{"asked_by":{"pane":"p6"}},"return_pane":"p7"}),
        ];
        let t = waiting_targets(&agents, &requests);
        let panes: Vec<_> = t.iter().map(|x| x["pane"].as_str().unwrap()).collect();
        assert_eq!(
            panes,
            ["p1", "p3", "p4", "p6"],
            "an agent's own request adds nothing"
        );
        assert_eq!(next_target(&t, None).unwrap()["agent"], "a");
        assert_eq!(next_target(&t, Some("p1")).unwrap()["agent"], "c");
        assert_eq!(next_target(&t, Some("p3")).unwrap()["request"], "r2");
        assert_eq!(next_target(&t, Some("p6")).unwrap()["pane"], "p1");
        assert_eq!(next_target(&t, Some("p2")).unwrap()["pane"], "p1");
        assert!(next_target(&waiting_targets(&agents[1..2], &[]), None).is_none());
    }
}
