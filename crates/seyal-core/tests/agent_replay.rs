//! Replay of recorded agent sessions against the current runtime.
//!
//! A recording (format 1, JSON Lines, made by `scripts/agent-recorder.py`) holds the hook events,
//! screen snapshots, process facts, input and daemon events of one scenario. Files live in
//! `tests/fixtures/agents/<kind>/`. This test checks that each file is well formed, then starts a
//! stand-in `sh -c` process under the recording's agent kind (so Core resolves that kind's hook
//! mapping) and delivers every recorded `hook` event through the path a real hook uses
//! (`seyalctl agent hook <kind> <event>` with the recorded stdin, against a daemon socket). After
//! each hook, `agent.get` must show the state the daemon recorded next.
//!
//! Honest limits: screen snapshots, process facts and input events are only checked for order and
//! shape; they are NOT fed to the stand-in (the runtime reads a real pty, and inventing that
//! would claim coverage this test does not have). Synthetic files are hand-made and never count
//! as live evidence; the summary line says how many live recordings were replayed.
mod common;

use std::{
    collections::BTreeSet,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};

const SOURCES: &[&str] = &["hook", "screen", "process", "input", "daemon", "marker"];
const RESULTS: &[&str] = &["completed", "aborted", "blocked"];
const SCENARIOS: &[&str] = &[
    "short",
    "pasted_multiline",
    "long_running",
    "queued",
    "interrupted",
    "approval",
    "self_continuing",
];
/// A quiet stand-in agent: it shows a prompt and waits for input, like an idle agent.
const STANDIN: &str = "echo standin-ready; printf '> '; while IFS= read -r l; do printf '> '; done";
const KINDS: &[&str] = &["claude", "codex"];

struct Event {
    seq: u64,
    source: String,
    name: String,
    data: Value,
}

struct Recording {
    synthetic: bool,
    kind: String,
    scenario: String,
    events: Vec<Event>,
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents")
}

fn str_field<'a>(v: &'a Value, key: &str, ctx: &str) -> Result<&'a str, String> {
    v[key]
        .as_str()
        .ok_or_else(|| format!("{ctx}: `{key}` must be a string"))
}

/// Parses and validates one recording. `file` is the file name (its prefix and stem are part of
/// the rules), `folder_kind` the kind folder it sits in.
fn parse(file: &str, folder_kind: &str, text: &str) -> Result<Recording, String> {
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty());
    let (_, first) = lines.next().ok_or(format!("{file}: empty file"))?;
    let header: Value = serde_json::from_str(first).map_err(|e| format!("{file}: line 1: {e}"))?;
    let ctx = format!("{file}: header");
    if header["type"] != "header" {
        return Err(format!("{ctx}: the first line must be the header"));
    }
    if header["format"] != 1 {
        return Err(format!("{ctx}: format must be 1"));
    }
    let synthetic = header["synthetic"]
        .as_bool()
        .ok_or(format!("{ctx}: `synthetic` must be a bool"))?;
    let masked = header["masked"]
        .as_bool()
        .ok_or(format!("{ctx}: `masked` must be a bool"))?;
    let label = str_field(&header, "label", &ctx)?;
    let kind = str_field(&header["agent"], "kind", &ctx)?.to_owned();
    str_field(&header["agent"], "version", &ctx)?;
    let scenario = str_field(&header, "scenario", &ctx)?.to_owned();
    if kind != folder_kind {
        return Err(format!(
            "{ctx}: agent.kind {kind} is in folder {folder_kind}"
        ));
    }
    let stem = file.strip_suffix(".jsonl").unwrap_or(file);
    let has_prefix = stem.starts_with("synthetic-");
    if synthetic {
        if !label.starts_with("SYNTHETIC") {
            return Err(format!(
                "{ctx}: a synthetic recording's label must start with SYNTHETIC"
            ));
        }
        if !has_prefix {
            return Err(format!(
                "{ctx}: a synthetic recording's file name must start with synthetic-"
            ));
        }
    } else {
        if !masked {
            return Err(format!(
                "{file}: a real recording must be masked (header masked=true) before it is committed"
            ));
        }
        if has_prefix {
            return Err(format!(
                "{ctx}: only synthetic recordings are named synthetic-*"
            ));
        }
    }
    if stem.trim_start_matches("synthetic-") != scenario {
        return Err(format!(
            "{ctx}: file name does not match scenario {scenario}"
        ));
    }

    let (mut events, mut last_mono, mut footer) = (Vec::new(), 0_u64, None);
    for (i, line) in lines {
        let ctx = format!("{file}: line {}", i + 1);
        if footer.is_some() {
            return Err(format!("{ctx}: nothing may follow the footer"));
        }
        let v: Value = serde_json::from_str(line).map_err(|e| format!("{ctx}: {e}"))?;
        match v["type"].as_str() {
            Some("footer") => footer = Some(v),
            Some("event") => {
                let seq = v["seq"]
                    .as_u64()
                    .ok_or(format!("{ctx}: `seq` must be an integer"))?;
                let want = events.len() as u64 + 1;
                if seq <= events.last().map_or(0, |e: &Event| e.seq) || seq != want {
                    return Err(format!(
                        "{ctx}: seq {seq} must strictly increase, starting at 1 (expected {want})"
                    ));
                }
                let mono = v["mono_ms"]
                    .as_u64()
                    .ok_or(format!("{ctx}: `mono_ms` must be an integer"))?;
                if mono < last_mono {
                    return Err(format!(
                        "{ctx}: mono_ms went backwards ({mono} < {last_mono})"
                    ));
                }
                last_mono = mono;
                str_field(&v, "wall", &ctx)?;
                let source = str_field(&v, "source", &ctx)?;
                if !SOURCES.contains(&source) {
                    return Err(format!("{ctx}: unknown source {source}"));
                }
                let name = str_field(&v, "name", &ctx)?;
                if !v["data"].is_object() {
                    return Err(format!("{ctx}: `data` must be an object"));
                }
                if source == "hook" {
                    let argv = v["data"]["argv"].as_array();
                    if !argv.is_some_and(|a| a.iter().all(Value::is_string)) {
                        return Err(format!("{ctx}: a hook needs data.argv (strings)"));
                    }
                    if v["data"].get("stdin").is_none() {
                        return Err(format!("{ctx}: a hook needs data.stdin"));
                    }
                }
                if source == "daemon" && name == "agent.state" && !v["data"]["state"].is_string() {
                    return Err(format!("{ctx}: agent.state needs a string data.state"));
                }
                events.push(Event {
                    seq,
                    source: source.into(),
                    name: name.into(),
                    data: v["data"].clone(),
                });
            }
            other => return Err(format!("{ctx}: unknown line type {other:?}")),
        }
    }
    let footer = footer.ok_or(format!("{file}: no footer line"))?;
    if footer["events"].as_u64() != Some(events.len() as u64) {
        return Err(format!(
            "{file}: footer says {} events, file has {}",
            footer["events"],
            events.len()
        ));
    }
    if !footer["result"]
        .as_str()
        .is_some_and(|r| RESULTS.contains(&r))
    {
        return Err(format!("{file}: footer result must be one of {RESULTS:?}"));
    }
    if !footer["notes"].is_array() {
        return Err(format!("{file}: footer notes must be an array"));
    }
    Ok(Recording {
        synthetic,
        kind,
        scenario,
        events,
    })
}

/// All recording files as (kind folder, file name, path), sorted.
fn fixture_files() -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    for kind in std::fs::read_dir(fixtures_dir()).expect("fixtures/agents exists") {
        let kind = kind.unwrap();
        if !kind.file_type().unwrap().is_dir() {
            continue;
        }
        for f in std::fs::read_dir(kind.path()).unwrap() {
            let f = f.unwrap();
            let name = f.file_name().to_string_lossy().into_owned();
            // Provider transcripts and raw ACP exchanges use different JSONL formats.
            if name.ends_with(".jsonl")
                && !name.starts_with("acp-")
                && !name.starts_with("transcript-")
                && !name.starts_with("account-transcript-")
            {
                out.push((
                    kind.file_name().to_string_lossy().into_owned(),
                    name,
                    f.path(),
                ));
            }
        }
    }
    out.sort();
    out
}

fn until<T>(what: &str, mut f: impl FnMut() -> Result<T, String>) -> T {
    // The deadline only bounds a failure; a loaded host is slow, not wrong.
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        match f() {
            Ok(v) => return v,
            Err(e) => assert!(Instant::now() < end, "timed out: {what}: {e}"),
        }
        thread::sleep(Duration::from_millis(40));
    }
}

/// `seyalctl agent <verb...>` with `stdin`, run as the agent's hook in `pane` would.
fn run_hook(sock: &Path, pane: &str, verb: &[String], stdin: &[u8]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_TOKEN")
        .arg("agent")
        .args(verb)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let bytes = stdin.to_vec();
    let writer = thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let out = child.wait_with_output().unwrap();
    let _ = writer.join();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

/// A recorded state word as the agent's state string: the recording's `data.state` (a plain
/// string such as `working`), trimmed and lower-cased. A recording that carries an event-style
/// name instead (`agent.state:working`) is reduced to the part after the last colon.
fn normalise_state(s: &str) -> String {
    s.trim()
        .rsplit(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

struct Summary {
    events: usize,
    hooks: usize,
    states_checked: usize,
    screens_not_fed: usize,
}

fn replay(file: &str, rec: &Recording) -> Summary {
    replay_session(file, rec, false)
}

fn replay_session(file: &str, rec: &Recording, stamped: bool) -> Summary {
    let sock = common::unique_socket(&format!("r{:x}", std::process::id()));
    let rt = Runtime::new();
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve(r, &s).unwrap());
    common::wait_ready(&sock);

    // The recorded terminal text is never executed. A deterministic work/ready transition
    // supplies the independent PTY evidence needed for managed turns. The replay qualifies
    // hook delivery and generation correlation only, not the provider's screen rules.
    let mut profile =
        serde_json::to_value(&seyal_core::agents::manifest::Manifest::builtin().kinds[&rec.kind])
            .unwrap();
    profile["rules"] = json!([
        {"id":"fixture-ready","state":"idle","last_line":[">"]},
        {"id":"fixture-working","state":"working","last_line":["esc to interrupt"]}
    ]);
    profile["drop_rules"] = json!(["*"]);
    let manifest = json!({"version":1,"kinds":{(rec.kind.as_str()):profile}});
    rt.call("agent.manifest_load", json!({"json":manifest.to_string()}))
        .unwrap_or_else(|error| panic!("{file}: install synthetic replay rules: {error}"));
    let gates = common::unique_dir("replay-gates");
    let argv = if stamped {
        json!([
            "/bin/sh",
            "-c",
            r#"stty -echo
i=0
printf 'standin-ready\r\n> '
while IFS= read -r line; do
  i=$((i+1))
  printf '\033[2J\033[Hesc to interrupt\r\n'
  while [ ! -f "$1/$i" ]; do sleep 0.05; done
  printf '\033[2J\033[Hstandin-ready\r\n> '
done"#,
            "fixture",
            gates
        ])
    } else {
        json!(["/bin/sh", "-c", STANDIN])
    };
    let ws = rt
        .call("workspace.create", json!({"name": "replay"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let started = rt
        .call(
            "agent.start",
            json!({"name": "replay", "kind": rec.kind, "argv": argv,
                   "placement": "tab", "workspace": ws}),
        )
        .unwrap_or_else(|e| panic!("{file}: agent.start: {} {}", e.code, e.message));
    until(&format!("{file}: the stand-in is idle"), || {
        let g = rt
            .call("agent.get", json!({"agent": "replay"}))
            .map_err(|e| e.message)?;
        if g["state"] == "idle" {
            Ok(())
        } else {
            Err(format!("state {}", g["state"]))
        }
    });
    let pane = started["pane"]
        .as_str()
        .unwrap_or_else(|| panic!("{file}: agent.start names no pane: {started}"))
        .to_owned();
    let state = |rt: &Arc<Runtime>| -> String {
        rt.call("agent.get", json!({"agent": "replay"}))
            .map(|g| g["state"].as_str().unwrap_or("").to_owned())
            .unwrap_or_default()
    };

    let mut sum = Summary {
        events: rec.events.len(),
        hooks: 0,
        states_checked: 0,
        screens_not_fed: 0,
    };
    let mut last_source_seq = 0;
    let mut pending: Option<(Value, Value)> = None;
    let mut finished = BTreeSet::new();
    let mut hook_count = 0;
    for (i, ev) in rec.events.iter().enumerate() {
        assert!(
            ev.seq > last_source_seq,
            "{file}: events out of order at seq {}",
            ev.seq
        );
        last_source_seq = ev.seq;
        match ev.source.as_str() {
            // The screen sampler and hook spool are separate event streams. Their first
            // adjacent state can be a transient redraw. A captured prompt receipt and
            // turn_finished event, in contrast, share Core's exact submission stamp.
            "daemon" if stamped && ev.name == "agent.prompt.result" => {
                assert!(pending.is_none(), "overlapping recorded prompts");
                assert_eq!(ev.data["exit"], 0);
                let original = ev.data["result"]["submission"].clone();
                assert!(original["session"].is_string() && original["generation"].is_u64());
                assert!(
                    !finished.contains(&original.to_string()),
                    "repeated submission"
                );
                let sent = rt
                    .call(
                        "agent.prompt",
                        json!({"agent":"replay","text":"local replay fixture"}),
                    )
                    .unwrap();
                let current = sent["submission"].clone();
                assert!(current["generation"].is_u64());
                until(
                    "the stand-in is independently working on this submission",
                    || {
                        let g = rt
                            .call("agent.get", json!({"agent":"replay"}))
                            .map_err(|e| e.message)?;
                        if g["submission"] == current
                            && g["lifecycle_state"] == "working"
                            && g["text"]
                                .as_str()
                                .is_some_and(|text| text.contains("esc to interrupt"))
                        {
                            Ok(())
                        } else {
                            Err("no observed work yet".to_owned())
                        }
                    },
                );
                pending = Some((original, current));
                hook_count = 0;
            }
            "daemon" if stamped && ev.name == "agent.state" && ev.data["turn_finished"] == true => {
                let (original, current) = pending.take().expect("turn ended without a prompt");
                assert_eq!(ev.data["submission"], original, "stale turn completion");
                assert_eq!(ev.data["session"], original["session"]);
                assert!(finished.insert(original.to_string()));
                assert!(hook_count > 0, "no hook in this turn");
                let before = rt.call("agent.get", json!({"agent":"replay"})).unwrap();
                assert_ne!(
                    before["submission_settled"], true,
                    "unbound hooks cannot settle independently"
                );
                std::fs::write(gates.join(finished.len().to_string()), b"ready").unwrap();
                let want = normalise_state(ev.data["state"].as_str().unwrap());
                assert!(
                    matches!(want.as_str(), "idle" | "done" | "failed"),
                    "unfinished state marked complete"
                );
                until(
                    &format!("{file}: terminal state of submission at seq {}", ev.seq),
                    || {
                        let g = rt
                            .call("agent.get", json!({"agent":"replay"}))
                            .map_err(|e| e.message)?;
                        if g["submission"] == current
                            && g["submission_settled"] == true
                            && g["state"] == want
                        {
                            Ok(())
                        } else {
                            Err(format!(
                                "have {}, settled {}, expected {want}",
                                g["state"], g["submission_settled"]
                            ))
                        }
                    },
                );
                sum.states_checked += 1;
            }
            "hook" => {
                sum.hooks += 1;
                hook_count += 1;
                let argv: Vec<&str> = ev.data["argv"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                // The recorded command is what the installed hook ran: `agent hook <kind> <event>`
                // (the daemon maps the payload) or `agent report <state>` (an event the profile
                // lists as a plain state, e.g. UserPromptSubmit -> working). It is replayed as
                // `seyalctl agent ...` and must agree with this event's name and kind.
                let at = argv.iter().position(|a| *a == "agent").unwrap_or_else(|| {
                    panic!("{file}: seq {}: argv {argv:?} has no `agent`", ev.seq)
                });
                let verb: Vec<String> = argv[at + 1..].iter().map(|s| (*s).to_owned()).collect();
                let hook_form = [String::from("hook"), rec.kind.clone(), ev.name.clone()];
                assert!(
                    verb == hook_form || (verb.len() == 2 && verb[0] == "report"),
                    "{file}: seq {}: argv {argv:?} is neither `agent hook {} {}` nor `agent report <state>`",
                    ev.seq,
                    rec.kind,
                    ev.name
                );
                let stdin = match &ev.data["stdin"] {
                    Value::String(s) => s.clone().into_bytes(),
                    other => other.to_string().into_bytes(),
                };
                let (code, text) = run_hook(&sock, &pane, &verb, &stdin);
                assert_eq!(
                    code, 0,
                    "{file}: seq {}: hook {} failed: {text}",
                    ev.seq, ev.name
                );
                if stamped {
                    // Direct working reports are checked here even if the original event
                    // pump observed the transition before the hook spool was drained.
                    if verb[0] == "report" && verb[1] == "working" {
                        until("reported work", || {
                            let got = state(&rt);
                            (got == "working").then_some(()).ok_or(got)
                        });
                        sum.states_checked += 1;
                    }
                    continue;
                }
                // Historical unstamped fixtures record the expected state after each hook.
                let expected = rec.events[i + 1..]
                    .iter()
                    .take_while(|e| e.source != "hook")
                    .find(|e| e.source == "daemon" && e.name == "agent.state")
                    .map(|e| normalise_state(e.data["state"].as_str().unwrap()));
                if let Some(want) = expected {
                    sum.states_checked += 1;
                    until(
                        &format!("{file}: seq {}: state after {}", ev.seq, ev.name),
                        || {
                            let got = state(&rt);
                            if got == want {
                                Ok(())
                            } else {
                                Err(format!("have {got:?}, recorded {want:?}"))
                            }
                        },
                    );
                }
            }
            "screen" => sum.screens_not_fed += 1,
            // process, input, daemon and marker events: order and shape only (checked above).
            _ => {}
        }
    }
    if stamped {
        assert!(pending.is_none(), "a recorded prompt never completed");
        assert!(finished.len() >= 2, "need consecutive submissions");
    }
    sum
}

#[test]
fn every_recording_replays_against_the_current_runtime() {
    let files = fixture_files();
    assert!(
        !files.is_empty(),
        "no recordings under {}",
        fixtures_dir().display()
    );
    let mut live = 0;
    for (kind, name, path) in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let rec = parse(name, kind, &text).unwrap_or_else(|e| panic!("{e}"));
        let sum = replay(&format!("{kind}/{name}"), &rec);
        if !rec.synthetic {
            live += 1;
        }
        eprintln!(
            "replay file={kind}/{name} source={} events={} hooks={} states_checked={} screens_not_fed={}",
            if rec.synthetic {
                "synthetic"
            } else {
                "recorded"
            },
            sum.events,
            sum.hooks,
            sum.states_checked,
            sum.screens_not_fed,
        );
    }
    eprintln!("live recordings replayed: {live}");
}

/// Exercise a locally recorded hook sequence without adding private recordings to the
/// repository. The recorder's masked output carries its own kind and scenario metadata.
#[test]
#[ignore = "requires SEYAL_TEST_AGENT_RECORDING pointing at a local masked recording"]
fn replay_a_masked_provider_session() {
    let path = PathBuf::from(std::env::var_os("SEYAL_TEST_AGENT_RECORDING").unwrap());
    assert!(path.is_absolute() && path.symlink_metadata().unwrap().is_file());
    assert!(
        path.metadata().unwrap().len() <= 32 << 20,
        "representative capture only"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    let header: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    let footer: Value = serde_json::from_str(text.lines().next_back().unwrap()).unwrap();
    assert_eq!(header["synthetic"], false);
    assert_eq!(header["masked"], true);
    assert_eq!(footer["result"], "completed");
    for note in footer["notes"].as_array().into_iter().flatten() {
        let note = note.as_str().unwrap_or_default();
        assert!(
            !note.contains("timed out") && !note.contains("never went quiet"),
            "a required recorder wait was not met"
        );
    }
    let kind = header["agent"]["kind"].as_str().unwrap();
    let scenario = header["scenario"].as_str().unwrap();
    for label in [kind, scenario] {
        assert!(
            !label.is_empty()
                && label.len() <= 128
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        );
    }
    let rec = parse(&format!("{scenario}.jsonl"), kind, &text).unwrap();
    let sum = replay_session(&format!("{kind}/{scenario}"), &rec, true);
    assert!(
        sum.hooks > 0 && sum.states_checked > 0,
        "no matched hook evidence"
    );
    eprintln!(
        "replayed {kind}/{scenario}: hooks={} states_checked={} screens_not_fed={}",
        sum.hooks, sum.states_checked, sum.screens_not_fed
    );
}

#[test]
fn each_scenario_exists_for_claude_and_codex() {
    let have: BTreeSet<(String, String)> = fixture_files()
        .into_iter()
        .filter_map(|(kind, name, path)| {
            let text = std::fs::read_to_string(path).ok()?;
            let rec = parse(&name, &kind, &text).ok()?;
            Some((rec.kind, rec.scenario))
        })
        .collect();
    for kind in KINDS {
        for scenario in SCENARIOS {
            assert!(
                have.contains(&((*kind).to_owned(), (*scenario).to_owned())),
                "no valid recording of scenario {scenario} for {kind} in tests/fixtures/agents/{kind}/"
            );
        }
    }
}

// --- the format checker rejects bad input ---

const HEADER: &str = r#"{"type":"header","format":1,"synthetic":true,"label":"SYNTHETIC: test","masked":true,"agent":{"kind":"claude","version":"x"},"scenario":"short"}"#;
const E1: &str =
    r#"{"type":"event","seq":1,"mono_ms":10,"wall":"w","source":"marker","name":"step","data":{}}"#;
const E2: &str =
    r#"{"type":"event","seq":2,"mono_ms":20,"wall":"w","source":"marker","name":"step","data":{}}"#;
const FOOTER: &str =
    r#"{"type":"footer","events":2,"ended_wall":"w","result":"completed","notes":[]}"#;
const FILE: &str = "synthetic-short.jsonl";

fn check(file: &str, lines: &[&str]) -> Result<Recording, String> {
    parse(file, "claude", &lines.join("\n"))
}
fn rejects(file: &str, lines: &[&str], why: &str) {
    match check(file, lines) {
        Ok(_) => panic!("accepted bad input, expected an error about {why}"),
        Err(e) => assert!(e.contains(why), "error {e:?} does not mention {why:?}"),
    }
}

#[test]
fn the_checker_accepts_a_good_file_and_rejects_each_kind_of_bad_one() {
    assert!(check(FILE, &[HEADER, E1, E2, FOOTER]).is_ok());
    rejects(FILE, &[E1, E2, FOOTER], "first line must be the header");
    rejects(FILE, &[HEADER, E1, E2], "no footer");
    rejects(
        FILE,
        &[HEADER, E1, E2, FOOTER, E2],
        "nothing may follow the footer",
    );
    rejects(FILE, &[HEADER, E1, E1, FOOTER], "strictly increase");
    rejects(FILE, &[HEADER, E2, FOOTER], "starting at 1");
    let back = E2.replace("\"mono_ms\":20", "\"mono_ms\":5");
    rejects(FILE, &[HEADER, E1, &back, FOOTER], "mono_ms went backwards");
    let odd = E1.replace("\"marker\"", "\"telepathy\"");
    rejects(FILE, &[HEADER, &odd, E2, FOOTER], "unknown source");
    rejects(FILE, &[HEADER, E1, FOOTER], "footer says");
    rejects(FILE, &[HEADER, "{not json", E2, FOOTER], "line 2");
    let bare = E1.replace(r#""source":"marker""#, r#""source":"hook""#);
    rejects(FILE, &[HEADER, &bare, E2, FOOTER], "needs data.argv");
}

#[test]
fn synthetic_and_real_recordings_follow_their_own_rules() {
    let unlabelled = HEADER.replace("SYNTHETIC: test", "just a test");
    rejects(
        FILE,
        &[&unlabelled, E1, E2, FOOTER],
        "label must start with SYNTHETIC",
    );
    rejects(
        "short.jsonl",
        &[HEADER, E1, E2, FOOTER],
        "file name must start with synthetic-",
    );
    let real = HEADER.replace(r#""synthetic":true"#, r#""synthetic":false"#);
    let unmasked = real.replace(r#""masked":true"#, r#""masked":false"#);
    rejects(
        "short.jsonl",
        &[&unmasked, E1, E2, FOOTER],
        "must be masked",
    );
    rejects(
        FILE,
        &[&real, E1, E2, FOOTER],
        "only synthetic recordings are named synthetic-",
    );
    let ok = check("short.jsonl", &[&real, E1, E2, FOOTER]).expect("a masked real file is valid");
    assert!(!ok.synthetic);
    rejects(
        "other.jsonl",
        &[&real, E1, E2, FOOTER],
        "does not match scenario",
    );
    let wrong_kind = HEADER.replace(r#""kind":"claude""#, r#""kind":"codex""#);
    rejects(FILE, &[&wrong_kind, E1, E2, FOOTER], "is in folder");
}
