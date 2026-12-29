//! The MCP stdio adapter does not let one request hold up the ones behind it (#134): a long
//! `agent.wait` runs on its own daemon connection, so a quick call on the same stdio stream is
//! answered while it is still waiting. Dispatch tests use scripted calls; the EOF, refused-restriction and lost-daemon regressions use a real daemon and the real adapter.
//!
//! Nothing here depends on timing: a blocked call is released by something the test observes (a
//! reply line, another call), and a lost wake-up would show as a failed assertion, not a hang
//! (every wait has a generous bound).
mod common;

use std::{
    collections::VecDeque,
    io::{BufRead, Cursor, Read, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::mcp::{CallFn, WaitCancellation, serve_concurrent};

const BOUND: Duration = Duration::from_secs(30);

/// A one-shot latch a blocked call waits on.
#[derive(Clone, Default)]
struct Latch(Arc<(Mutex<bool>, Condvar)>);
impl Latch {
    fn release(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }
    /// True if released within the bound.
    fn wait(&self) -> bool {
        let g = self.0.0.lock().unwrap();
        let (g, _) = self
            .0
            .1
            .wait_timeout_while(g, BOUND, |released| !*released)
            .unwrap();
        *g
    }
}

/// Collects output; `on_line` sees each complete reply line as it is flushed.
struct Out {
    buf: Arc<Mutex<Vec<u8>>>,
    seen: usize,
    on_line: Box<dyn Fn(&Value) + Send>,
    fail: bool,
}
impl Out {
    fn new(on_line: impl Fn(&Value) + Send + 'static) -> (Out, Arc<Mutex<Vec<u8>>>) {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let out = Out {
            buf: buf.clone(),
            seen: 0,
            on_line: Box::new(on_line),
            fail: false,
        };
        (out, buf)
    }
}
impl Write for Out {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.fail {
            return Err(std::io::Error::other("peer closed"));
        }
        self.buf.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        let text = String::from_utf8(self.buf.lock().unwrap().clone()).unwrap();
        for l in text.lines().skip(self.seen) {
            // Every line is whole JSON, never a fragment of two replies.
            (self.on_line)(&serde_json::from_str(l).expect("a whole reply line"));
        }
        self.seen = text.lines().count();
        Ok(())
    }
}

fn replies(buf: &Arc<Mutex<Vec<u8>>>) -> Vec<Value> {
    String::from_utf8(buf.lock().unwrap().clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn tool(id: u64, name: &str) -> String {
    format!(
        "{}\n",
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":{}}})
    )
}
fn ping(id: u64) -> String {
    format!("{}\n", json!({"jsonrpc":"2.0","id":id,"method":"ping"}))
}
fn ids(r: &[Value]) -> Vec<u64> {
    r.iter().map(|v| v["id"].as_u64().unwrap()).collect()
}
fn text(r: &Value) -> String {
    r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The real stdio adapter on `socket`, with no inherited token or scopes.
fn real_adapter(
    socket: &std::path::Path,
) -> (
    std::process::Child,
    std::process::ChildStdin,
    std::io::BufReader<std::process::ChildStdout>,
) {
    real_adapter_with_token(socket, None)
}

fn real_adapter_with_token(
    socket: &std::path::Path,
    token: Option<&str>,
) -> (
    std::process::Child,
    std::process::ChildStdin,
    std::io::BufReader<std::process::ChildStdout>,
) {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_seyal-mcp"));
    cmd.env("SEYAL_SOCKET", socket)
        .env_remove("SEYAL_TOKEN")
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_SCOPES")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    if let Some(token) = token {
        cmd.env("SEYAL_TOKEN", token);
    }
    let mut child = cmd.spawn().unwrap();
    let input = child.stdin.take().unwrap();
    let output = std::io::BufReader::new(child.stdout.take().unwrap());
    (child, input, output)
}

/// Sends one `seyal_call` and returns its reply line.
fn call_action(
    input: &mut impl Write,
    output: &mut impl BufRead,
    id: u64,
    action: &str,
    params: Value,
) -> Value {
    let msg = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"seyal_call","arguments":{"action":action,"params":params}}});
    writeln!(input, "{msg}").unwrap();
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["id"], id, "{reply}");
    reply
}

fn is_error(reply: &Value) -> bool {
    reply["result"]["isError"] == true
}

fn access_notice_daemon(
    name: &str,
) -> (
    common::Daemon,
    std::path::PathBuf,
    seyal_core::client::Client,
) {
    use std::process::{Command, Stdio};

    let dir = common::unique_dir(name);
    let socket = dir.join("core.sock");
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&socket)
        .env("SEYAL_STATE_DIR", &dir)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let daemon = common::Daemon {
        child,
        extra: vec![],
    };
    common::wait_ready(&socket);
    let owner = seyal_core::client::Client::connect(&socket).unwrap();
    (daemon, socket, owner)
}

fn access_notices(owner: &mut seyal_core::client::Client) -> Vec<Value> {
    owner.call("events.poll", json!({"after": 0})).unwrap()["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "agent.access_denied")
        .map(|event| event["data"].clone())
        .collect()
}

#[test]
fn agent_access_notice_is_for_actions_and_is_bounded_across_mcp_connections() {
    let (mut daemon, socket, mut owner) = access_notice_daemon("agent-access-notice");
    owner
        .call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    for action in ["agent.list", "agent.start", "agent.start"] {
        let (mut adapter, mut input, mut output) = real_adapter(&socket);
        let reply = call_action(
            &mut input,
            &mut output,
            1,
            action,
            json!({"kind": "never-start-this-agent"}),
        );
        assert!(is_error(&reply));
        assert!(text(&reply).contains("mcp profile is off"), "{reply}");
        drop(input);
        assert!(adapter.wait().unwrap().success());
        if action == "agent.list" {
            assert!(access_notices(&mut owner).is_empty());
        }
    }
    assert_eq!(
        access_notices(&mut owner),
        vec![json!({"reason": "shared_mcp_off"})]
    );
    owner.call("core.stop", json!({})).unwrap();
    assert!(daemon.wait().unwrap().success());
}

#[test]
fn an_external_mcp_token_refusal_offers_reconnect_once() {
    let (mut daemon, socket, mut owner) = access_notice_daemon("agent-connection-access");
    let token = owner
        .call(
            "token.issue",
            json!({
                "kind": "agent", "label": "expired connection fixture", "subject": "external-client",
                "ttl_secs": 60, "scopes": ["control", "read"]
            }),
        )
        .unwrap();
    owner
        .call("token.revoke", json!({"token_id": token["token_id"]}))
        .unwrap();

    let (mut adapter, mut input, mut output) =
        real_adapter_with_token(&socket, token["token"].as_str());
    let inventory = call_action(&mut input, &mut output, 1, "agent.list", json!({}));
    assert!(is_error(&inventory), "{inventory}");
    assert!(text(&inventory).contains("auth_failed"), "{inventory}");
    assert_eq!(
        access_notices(&mut owner),
        vec![json!({"reason": "connection_credential"})]
    );
    let denied = call_action(&mut input, &mut output, 2, "agent.start", json!({}));
    assert!(is_error(&denied), "{denied}");
    assert!(text(&denied).contains("auth_failed"), "{denied}");
    assert_eq!(
        access_notices(&mut owner),
        vec![json!({"reason": "connection_credential"})]
    );
    drop(input);
    assert!(adapter.wait().unwrap().success());
    owner.call("core.stop", json!({})).unwrap();
    assert!(daemon.wait().unwrap().success());
}

#[test]
fn a_pane_target_refusal_does_not_disclose_target_details_in_the_access_notice() {
    use seyal_core::client::Client;

    let (mut daemon, socket, mut owner) = access_notice_daemon("agent-access-target");
    let mut pane = || {
        owner
            .call("pane.new", json!({"argv": ["/bin/sleep", "60"]}))
            .unwrap()["pane"]
            .clone()
    };
    let permitted = pane();
    let unrelated = pane();
    let grant = owner
        .call(
            "token.issue",
            json!({
                "kind": "agent", "label": "pane access test", "subject": "test-client",
                "ttl_secs": 60, "scopes": ["control", "read"], "panes": [permitted]
            }),
        )
        .unwrap();

    let mut client = Client::connect(&socket).unwrap();
    client
        .call("core.auth", json!({"token": grant["token"]}))
        .unwrap();
    client
        .call("pane.focus", json!({"pane": permitted}))
        .unwrap();
    let denied = client
        .call("pane.focus", json!({"pane": unrelated}))
        .unwrap_err();
    assert!(denied.to_string().contains("denied"), "{denied}");
    assert_eq!(
        access_notices(&mut owner),
        vec![json!({"reason": "outside_grant"})]
    );
    assert!(
        access_notices(&mut client).is_empty(),
        "the notice is for the owner, not the target-restricted caller"
    );
    drop(client);
    owner.call("core.stop", json!({})).unwrap();
    assert!(daemon.wait().unwrap().success());
}

#[test]
fn registered_agent_placement_works_through_mcp_without_direct_pane_actions() {
    use seyal_core::client::Client;
    use std::process::{Command, Stdio};

    let dir = common::unique_dir("mcp-placement");
    let socket = dir.join("core.sock");
    let launch_cwd = dir.join("agent-cwd");
    std::fs::create_dir(&launch_cwd).unwrap();
    std::os::unix::fs::symlink("/bin/sh", dir.join("review-agent")).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&socket)
        .env("SEYAL_STATE_DIR", &dir)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let mut daemon = common::Daemon {
        child,
        extra: vec![],
    };
    common::wait_ready(&socket);
    let mut owner = Client::connect(&socket).unwrap();
    owner
        .call("settings.set", json!({"key":"mcp.grant", "value":true}))
        .unwrap();
    // A person registers a hermetic stand-in for Codex. Check its output to prove that the
    // requested placement spawns the registered program in a real PTY.
    let argv = [
        "./review-agent",
        "-c",
        "printf 'ready: %s\\n' \"$SEYAL_AGENT_NAME\"; read line",
    ];
    let manifest = json!({"version":1, "kinds":{"codex":{"command":argv}}});
    owner
        .call("agent.manifest_load", json!({"json":manifest.to_string()}))
        .unwrap();
    let anchor = owner
        .call(
            "agent.start",
            json!({"kind":"codex", "placement":"tab", "cwd":launch_cwd}),
        )
        .unwrap();
    let mut issue = json!({"kind":"agent", "label":"review", "subject":"review",
        "ttl_secs":600, "profile":"mcp"});
    let preview = owner.call("token.issue", issue.clone()).unwrap();
    issue["confirm"] = json!(true);
    issue["digest"] = preview["digest"].clone();
    let token = owner.call("token.issue", issue).unwrap();

    for (profile, token) in [("shared", None), ("issued", Some(&token["token"]))] {
        let (mut adapter, mut input, mut output) = real_adapter(&socket);
        let mut call = |action, args| call_action(&mut input, &mut output, 1, action, args);
        if let Some(token) = token {
            let bound = call("core.auth", json!({"token":token}));
            assert!(!is_error(&bound), "{bound}");
        }
        let before = owner.call("layout.get", json!({})).unwrap()["model"].clone();
        let direct = call("pane.new", json!({"argv":argv}));
        assert!(
            text(&direct).contains("token.issue") && text(&direct).contains("reconnect"),
            "{direct}"
        );
        let explicit = call(
            "agent.start",
            json!({"kind":"codex", "argv":argv,
            "placement":"split", "anchor":anchor["pane"]}),
        );
        for denied in [&direct, &explicit] {
            assert!(
                is_error(denied) && text(denied).contains("pane.new"),
                "{denied}"
            );
        }
        assert_eq!(
            owner.call("layout.get", json!({})).unwrap()["model"],
            before
        );

        let started = ["split", "tab", "auto"].map(|placement| {
            let reply = call(
                "agent.start",
                json!({"name":format!("{profile}-{placement}"),
                "kind":"codex", "placement":placement, "anchor":anchor["pane"], "cwd":launch_cwd}),
            );
            (placement, reply)
        });
        assert!(
            started.iter().all(|(_, reply)| !is_error(reply)),
            "{profile}: {started:?}"
        );
        for (placement, reply) in started {
            let agent: Value = serde_json::from_str(&text(&reply)).unwrap();
            assert_ne!(agent["pane"], anchor["pane"], "{agent}");
            assert!(agent["pane"].is_string(), "{agent}");
            assert_eq!(
                agent["tab"]["id"] == anchor["tab"]["id"],
                placement != "tab",
                "{agent}"
            );
            let layout = call("layout.get", json!({}));
            assert!(!is_error(&layout), "{layout}");
            let layout: Value = serde_json::from_str(&text(&layout)).unwrap();
            let tab_id = agent["tab"]["id"].as_str().unwrap();
            let tiles = layout["rects"][tab_id].as_array().expect("tab in layout");
            assert!(
                tiles.iter().any(|tile| tile["pane"] == agent["pane"]),
                "{tiles:?}"
            );

            let name = agent["agent"].as_str().unwrap();
            let marker = format!("ready: {name}");
            let ready = call(
                "session.wait",
                json!({"session":agent["session"], "contains":marker, "timeout_ms":5000}),
            );
            assert!(!is_error(&ready), "{ready}");
            let ready: Value = serde_json::from_str(&text(&ready)).unwrap();
            assert_eq!(ready["matched"], true, "{ready}");
            let read = call("agent.read", json!({"agent": name}));
            assert!(!is_error(&read), "{read}");
            let read: Value = serde_json::from_str(&text(&read)).unwrap();
            assert!(read["text"].as_str().unwrap().contains(&marker), "{read}");

            let closed = call("agent.close", json!({"agent": name, "confirm":true}));
            assert!(!is_error(&closed), "{closed}");
        }

        drop(input);
        assert!(adapter.wait().unwrap().success());
    }
    owner.call("core.stop", json!({})).unwrap();
    assert!(daemon.wait().unwrap().success());
}

#[test]
fn a_quick_call_is_answered_while_a_long_wait_is_still_running() {
    let release = Latch::default();
    let factory = {
        let release = release.clone();
        move |_| -> CallFn {
            let release = release.clone();
            Box::new(move |action: &str, _| match action {
                // The wait ends only when the quick call has run: if requests were handled one
                // at a time it would never be released.
                "agent.wait" => Ok(json!({"released": release.wait()})),
                _ => {
                    release.release();
                    Ok(json!({"quick": true}))
                }
            })
        }
    };
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let finished = finished.clone();
        move |_| {
            finished.fetch_add(1, SeqCst);
        }
    });
    let input = [tool(1, "seyal_agent_wait"), tool(2, "seyal_agent_list")].concat();
    serve_concurrent(&mut Lockstep::until(input, finished, 2), out, 4, factory).unwrap();
    let r = replies(&buf);
    // Both are answered. Which reply is written first is a race (the quick call releases the wait
    // before it returns), so the proof is that the wait was released: handled one at a time it
    // never would be.
    let mut got = ids(&r);
    got.sort_unstable();
    assert_eq!(got, [1, 2], "{r:?}");
    let wait = r.iter().find(|v| v["id"] == 1).unwrap();
    assert!(text(wait).contains("\"released\": true"), "{r:?}");
}

#[test]
fn a_list_is_answered_while_delegation_waits_for_readiness() {
    let release = Latch::default();
    let started = Arc::new(AtomicUsize::new(0));
    let answered = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let (release, answered) = (release.clone(), answered.clone());
        move |reply| {
            answered.fetch_add(1, SeqCst);
            if reply["id"] == 2 {
                release.release();
            }
        }
    });
    let mut input = Lockstep {
        pending: [tool(2, "seyal_agent_list").into_bytes()].into(),
        cur: format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"seyal_call","arguments":{"action":"agent.delegate",
                "params":{"parent":"boss","name":"child","kind":"generic","prompt":"work"}}}})
        )
        .into_bytes(),
        eof: Some((answered, 2)),
        pos: 0,
        delivered: 1,
        answered: started.clone(),
    };
    serve_concurrent(&mut input, out, 1, |_| {
        let (started, release) = (started.clone(), release.clone());
        Box::new(move |action, _| match action {
            "agent.delegate" => {
                started.fetch_add(1, SeqCst);
                Ok(json!({"released": release.wait()}))
            }
            "agent.list" => Ok(json!({"listed": true})),
            _ => panic!("unexpected action {action}"),
        })
    })
    .unwrap();
    let r = replies(&buf);
    assert_eq!(ids(&r), [2, 1], "{r:?}");
    assert!(text(&r[1]).contains("\"released\": true"), "{r:?}");
}

#[test]
fn ping_and_initialize_are_answered_while_every_worker_is_busy() {
    let release = Latch::default();
    let factory = {
        let release = release.clone();
        move |_| -> CallFn {
            let release = release.clone();
            Box::new(move |_, _| Ok(json!({"released": release.wait()})))
        }
    };
    // The ping reply is what releases the blocked call.
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let (release, finished) = (release.clone(), finished.clone());
        move |v| {
            finished.fetch_add(1, SeqCst);
            if v["id"] == 2 {
                release.release();
            }
        }
    });
    let input = [tool(1, "seyal_agent_wait"), ping(2)].concat();
    serve_concurrent(&mut Lockstep::until(input, finished, 2), out, 1, factory).unwrap();
    let r = replies(&buf);
    assert_eq!(ids(&r), [2, 1], "{r:?}");
    assert!(text(&r[1]).contains("\"released\": true"), "{r:?}");
}

#[test]
fn a_read_is_answered_with_eight_outstanding_waits() {
    let release = Latch::default();
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let release = release.clone();
        let finished = finished.clone();
        move |reply| {
            finished.fetch_add(1, SeqCst);
            if reply["id"] == 9 {
                release.release();
            }
        }
    });
    let started = Arc::new(AtomicUsize::new(0));
    let mut input = Lockstep {
        pending: [tool(9, "seyal_agent_read").into_bytes()].into(),
        cur: (1..=8)
            .map(|id| tool(id, "seyal_agent_wait"))
            .collect::<String>()
            .into_bytes(),
        eof: Some((finished.clone(), 9)),
        pos: 0,
        delivered: 8,
        answered: started.clone(),
    };
    serve_concurrent(&mut input, out, 8, |_| {
        let release = release.clone();
        let started = started.clone();
        Box::new(move |action, _| match action {
            "agent.wait" => {
                started.fetch_add(1, SeqCst);
                Ok(json!({"released": release.wait()}))
            }
            "agent.read" => Ok(json!({"read": true})),
            _ => panic!("unexpected action {action}"),
        })
    })
    .unwrap();
    let r = replies(&buf);
    assert_eq!(r.len(), 9);
    assert_eq!(r[0]["id"], 9);
    assert!(text(&r[0]).contains("\"read\": true"));
    assert!(
        r[1..]
            .iter()
            .all(|r| text(r).contains("\"released\": true"))
    );
}

#[test]
fn a_ninth_wait_gets_busy_while_the_reader_keeps_dispatching() {
    let release = Latch::default();
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let release = release.clone();
        let finished = finished.clone();
        move |reply| {
            finished.fetch_add(1, SeqCst);
            if reply["id"] == 10 {
                release.release();
            }
        }
    });
    let input = (1..=9)
        .map(|id| tool(id, "seyal_agent_wait"))
        .chain([ping(10)])
        .collect::<String>();
    serve_concurrent(&mut Lockstep::until(input, finished, 10), out, 8, |_| {
        let release = release.clone();
        Box::new(move |_, _| Ok(json!({"released": release.wait()})))
    })
    .unwrap();
    let r = replies(&buf);
    assert_eq!(r.len(), 10);
    assert_eq!(ids(&r[..2]), [9, 10]);
    assert_eq!(r[0]["error"]["code"], -32000);
    assert!(r[0]["error"]["message"].as_str().unwrap().contains("busy"));
    assert!(
        r[2..]
            .iter()
            .all(|r| text(r).contains("\"released\": true"))
    );
}

#[test]
fn cancellation_ends_only_the_wait_with_the_matching_id() {
    cancellation_reply(tool(2, "seyal_agent_wait"), -32800, "wait cancelled");
}

#[test]
fn cancelling_a_prompt_wait_after_dispatch_leaves_the_outcome_unknown() {
    let prompt = json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"seyal_agent_prompt","arguments":{"agent":"a","text":"work","wait":true}}});
    cancellation_reply(format!("{prompt}\n"), -32000, "outcome_unknown");
}

fn cancellation_reply(second: String, code: i32, message: &str) {
    let release = Latch::default();
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let release = release.clone();
        let finished = finished.clone();
        move |reply| {
            finished.fetch_add(1, SeqCst);
            if reply["id"] == 2 {
                release.release();
            }
        }
    });
    let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled",
        "params":{"requestId":2}});
    let started = Arc::new(AtomicUsize::new(0));
    // Release the cancellation line only once both calls have entered their waits.
    let mut input = Lockstep {
        pending: [format!("{cancel}\n").into_bytes()].into(),
        cur: [tool(1, "seyal_agent_wait"), second].concat().into_bytes(),
        eof: Some((finished.clone(), 2)),
        pos: 0,
        delivered: 2,
        answered: started.clone(),
    };
    serve_concurrent(
        &mut input,
        out,
        8,
        |cancellation: Option<Arc<WaitCancellation>>| {
            let release = release.clone();
            let cancellation = cancellation.unwrap();
            let started = started.clone();
            Box::new(move |_, _| {
                started.fetch_add(1, SeqCst);
                let end = Instant::now() + BOUND;
                while !cancellation.is_cancelled() && Instant::now() < end {
                    if *release.0.0.lock().unwrap() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(json!({"cancelled": cancellation.is_cancelled()}))
            })
        },
    )
    .unwrap();
    let r = replies(&buf);
    assert_eq!(ids(&r), [2, 1]);
    assert_eq!(r[0]["error"]["code"], code);
    assert!(r[0]["error"]["message"].as_str().unwrap().contains(message));
    assert!(text(&r[1]).contains("\"cancelled\": false"));
}

/// Input that gives out the next request only once every earlier request has been answered, as
/// a client that waits for each reply does.
struct Lockstep {
    eof: Option<(Arc<AtomicUsize>, usize)>,
    pending: VecDeque<Vec<u8>>,
    cur: Vec<u8>,
    pos: usize,
    delivered: usize,
    answered: Arc<AtomicUsize>,
}
impl Lockstep {
    fn until(input: String, answered: Arc<AtomicUsize>, count: usize) -> Self {
        Self {
            eof: Some((answered.clone(), count)),
            cur: input.into_bytes(),
            pos: 0,
            pending: VecDeque::new(),
            delivered: 0,
            answered,
        }
    }
}
impl Read for Lockstep {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = {
            let b = self.fill_buf()?;
            let n = b.len().min(out.len());
            out[..n].copy_from_slice(&b[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}
impl BufRead for Lockstep {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.pos >= self.cur.len() {
            let Some(next) = self.pending.pop_front() else {
                if let Some((answered, count)) = &self.eof {
                    let end = Instant::now() + BOUND;
                    while answered.load(SeqCst) < *count {
                        assert!(Instant::now() < end, "a reply never came before EOF");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                return Ok(&[]);
            };
            let end = Instant::now() + BOUND;
            while self.answered.load(SeqCst) < self.delivered {
                assert!(Instant::now() < end, "a reply never came");
                std::thread::sleep(Duration::from_millis(1));
            }
            self.delivered += 1;
            self.cur = next;
            self.pos = 0;
        }
        Ok(&self.cur[self.pos..])
    }
    fn consume(&mut self, n: usize) {
        self.pos += n;
    }
}

#[test]
fn a_wait_asked_after_a_restriction_runs_only_once_it_applies() {
    use std::sync::atomic::AtomicBool;
    let restricted = Arc::new(AtomicBool::new(false));
    let factory = {
        let restricted = restricted.clone();
        move |_| -> CallFn {
            let restricted = restricted.clone();
            Box::new(move |action: &str, _| match action {
                "core.restrict" => {
                    std::thread::sleep(Duration::from_millis(300));
                    restricted.store(true, SeqCst);
                    Ok(json!({"restricted": true}))
                }
                "agent.wait" => Ok(json!({"saw_restriction": restricted.load(SeqCst)})),
                _ => Ok(json!({})),
            })
        }
    };
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let finished = finished.clone();
        move |_| {
            finished.fetch_add(1, SeqCst);
        }
    });
    let input = [tool(1, "seyal_core_restrict"), tool(2, "seyal_agent_wait")].concat();
    serve_concurrent(&mut Lockstep::until(input, finished, 2), out, 4, factory).unwrap();
    let r = replies(&buf);
    let wait = r
        .iter()
        .find(|v| v["id"] == 2)
        .expect("the wait is answered");
    assert!(
        text(wait).contains("\"saw_restriction\": true"),
        "the wait ran before the restriction applied: {r:?}"
    );
}

#[test]
fn pipelined_routine_calls_run_in_input_order() {
    let (out, buf) = Out::new(|_| {});
    let input = [tool(1, "seyal_pane_new"), tool(2, "seyal_layout_get")].concat();
    serve_concurrent(&mut Cursor::new(input), out, 8, |_| {
        let mut created = false;
        Box::new(move |action, _| {
            if action == "pane.new" {
                created = true;
            }
            Ok(json!({"created": created}))
        })
    })
    .unwrap();
    let r = replies(&buf);
    assert_eq!(ids(&r), [1, 2]);
    assert!(text(&r[1]).contains("\"created\": true"));
}

#[test]
fn a_client_that_waits_for_each_reply_uses_one_connection() {
    let made = Arc::new(AtomicUsize::new(0));
    let factory = {
        let made = made.clone();
        move |_| -> CallFn {
            made.fetch_add(1, SeqCst);
            Box::new(|_, _| Ok(json!({"ok": true})))
        }
    };
    let answered = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let answered = answered.clone();
        move |_| {
            answered.fetch_add(1, SeqCst);
        }
    });
    let mut input = Lockstep {
        eof: None,
        pending: (1..=6)
            .map(|i| tool(i, "seyal_agent_list").into_bytes())
            .collect(),
        cur: vec![],
        pos: 0,
        delivered: 0,
        answered,
    };
    serve_concurrent(&mut input, out, 8, factory).unwrap();
    assert_eq!(ids(&replies(&buf)), [1, 2, 3, 4, 5, 6]);
    assert_eq!(
        made.load(SeqCst),
        1,
        "one request at a time needs one connection"
    );
}

#[test]
fn each_concurrent_request_gets_its_own_connection_and_its_own_reply() {
    let made = Arc::new(AtomicUsize::new(0));
    let release = Latch::default();
    let factory = {
        let (made, release) = (made.clone(), release.clone());
        move |_| -> CallFn {
            made.fetch_add(1, SeqCst);
            let release = release.clone();
            Box::new(move |_, _| Ok(json!({"released": release.wait()})))
        }
    };
    // Three requests are running at once when the third reply is not yet possible: release them
    // all once a ping sent after them has been answered.
    let finished = Arc::new(AtomicUsize::new(0));
    let (out, buf) = Out::new({
        let release = release.clone();
        let finished = finished.clone();
        move |v| {
            finished.fetch_add(1, SeqCst);
            if v["id"] == 4 {
                release.release();
            }
        }
    });
    let input = [
        tool(1, "seyal_agent_wait"),
        tool(2, "seyal_agent_wait"),
        tool(3, "seyal_agent_wait"),
        ping(4),
    ]
    .concat();
    serve_concurrent(&mut Lockstep::until(input, finished, 4), out, 8, factory).unwrap();
    let r = replies(&buf);
    let mut got = ids(&r);
    assert_eq!(got.remove(0), 4, "the ping is answered first: {r:?}");
    got.sort_unstable();
    assert_eq!(got, [1, 2, 3], "every request is answered once");
    assert_eq!(made.load(SeqCst), 3);
}

#[test]
fn a_closed_output_ends_the_server_with_the_write_error() {
    let (mut out, _) = Out::new(|_| {});
    out.fail = true;
    let input: String = (1..=50).map(ping).collect();
    let e = serve_concurrent(
        &mut Cursor::new(input.into_bytes()),
        out,
        4,
        |_| -> CallFn { Box::new(|_, _| Ok(json!({}))) },
    )
    .unwrap_err();
    assert_eq!(e.to_string(), "peer closed");
}

#[test]
fn an_oversized_line_is_refused_and_reading_goes_on() {
    let (out, buf) = Out::new(|_| {});
    let mut input = vec![b'x'; seyal_core::mcp::MAX_LINE_BYTES + 1];
    input.push(b'\n');
    input.extend_from_slice(ping(7).as_bytes());
    serve_concurrent(&mut Cursor::new(input), out, 4, |_| -> CallFn {
        Box::new(|_, _| Ok(json!({})))
    })
    .unwrap();
    let r = replies(&buf);
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[0]["error"]["code"], -32600);
    assert_eq!(r[1]["id"], 7);
}

#[test]
fn eof_cancels_an_active_daemon_wait_and_releases_its_slot() {
    use seyal_core::{limits::Gauges, runtime::Runtime, server};
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };

    let rt = Runtime::new();
    let session = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
        )
        .unwrap()["session"]
        .clone();
    let socket = common::unique_socket("mcp-eof");
    let gauges = Arc::new(Gauges::default());
    std::thread::spawn({
        let (rt, socket, gauges) = (rt.clone(), socket.clone(), gauges.clone());
        move || server::serve_new_with(rt, &socket, gauges, || {}).unwrap()
    });
    common::wait_ready(&socket);
    let start_bridge = || {
        Command::new(env!("CARGO_BIN_EXE_seyal-mcp"))
            .env("SEYAL_SOCKET", &socket)
            .env_remove("SEYAL_TOKEN")
            .env_remove("SEYAL_PANE_TOKEN")
            .env_remove("SEYAL_SCOPES")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let request = |timeout_ms| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"seyal_call","arguments":{"action":"session.wait",
            "params":{"session":session,"contains":"never","timeout_ms":timeout_ms}}}})
    };
    let until = |condition: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "daemon wait slot did not change");
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    let mut bridge = start_bridge();
    let mut input = bridge.stdin.take().unwrap();
    writeln!(input, "{}", request(60_000)).unwrap();
    until(&|| gauges.in_flight().1 == 1);
    drop(input);
    until(&|| gauges.in_flight().1 == 0);
    assert!(bridge.wait().unwrap().success());

    let mut bridge = start_bridge();
    let mut input = bridge.stdin.take().unwrap();
    writeln!(input, "{}", request(100)).unwrap();
    let mut reply = String::new();
    BufReader::new(bridge.stdout.take().unwrap())
        .read_line(&mut reply)
        .unwrap();
    assert!(reply.contains("timed_out"), "{reply}");
    drop(input);
    assert!(bridge.wait().unwrap().success());
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_refused_restriction_that_reads_like_a_lost_daemon_keeps_later_waits_closed() {
    use seyal_core::{limits::Gauges, runtime::Runtime, server};

    let rt = Runtime::new();
    let session = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
        )
        .unwrap()["session"]
        .clone();
    let socket = common::unique_socket("mcp-refused");
    let gauges = Arc::new(Gauges::default());
    std::thread::spawn({
        let (rt, socket, gauges) = (rt.clone(), socket.clone(), gauges.clone());
        move || server::serve_new_with(rt, &socket, gauges, || {}).unwrap()
    });
    common::wait_ready(&socket);
    let (mut adapter, mut input, mut output) = real_adapter(&socket);

    // The daemon refuses the unknown profile and names it in its reply.
    let refused = call_action(
        &mut input,
        &mut output,
        1,
        "core.restrict",
        json!({"profile": "daemon closed"}),
    );
    assert!(is_error(&refused), "{refused}");
    assert!(
        text(&refused).contains("no profile daemon closed"),
        "the refusal must read like a lost daemon for this test to mean anything: {refused}"
    );
    // A wait runs on a new connection: it must not get the grant the refusal took away.
    let wait = call_action(
        &mut input,
        &mut output,
        2,
        "session.wait",
        json!({"session": session, "contains": "never", "timeout_ms": 100}),
    );
    assert!(is_error(&wait), "{wait}");
    assert!(text(&wait).contains("restart the adapter"), "{wait}");
    assert!(!text(&wait).contains("timed_out"), "the wait ran: {wait}");
    // The refused routine connection holds nothing either.
    let list = call_action(&mut input, &mut output, 3, "session.list", json!({}));
    assert!(is_error(&list), "{list}");

    drop(input);
    assert!(adapter.wait().unwrap().success());
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_lost_daemon_is_not_a_refusal_and_reconnects_keep_the_restriction() {
    use seyal_core::client::Client;
    use std::process::{Child, Command, Stdio};

    let dir = common::unique_dir("mcp-lost");
    let socket = dir.join("core.sock");
    let start = || -> Child {
        Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&socket)
            .env("SEYAL_STATE_DIR", &dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let scopes = |reply: &Value| -> Value {
        serde_json::from_str::<Value>(&text(reply)).unwrap()["caller"]["scopes"].clone()
    };
    let mut daemon = start();
    common::wait_ready(&socket);
    let (mut adapter, mut input, mut output) = real_adapter(&socket);

    let narrowed = call_action(
        &mut input,
        &mut output,
        1,
        "core.restrict",
        json!({"scopes": ["read"]}),
    );
    assert!(!is_error(&narrowed), "{narrowed}");
    let info = call_action(&mut input, &mut output, 2, "core.info", json!({}));
    assert_eq!(scopes(&info), json!(["read"]), "{info}");

    // The daemon dies between calls and a new one serves the same socket.
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    let mut daemon = start();
    common::wait_ready(&socket);

    // The routine connection's next call fails on the dead link; that is not a refusal.
    let lost = call_action(&mut input, &mut output, 3, "session.list", json!({}));
    assert!(is_error(&lost), "{lost}");
    assert!(!text(&lost).contains("restart the adapter"), "{lost}");
    // The next call reconnects and the earlier restriction is applied again.
    let info = call_action(&mut input, &mut output, 4, "core.info", json!({}));
    assert!(!is_error(&info), "{info}");
    assert_eq!(scopes(&info), json!(["read"]), "{info}");
    // A wait on its own new connection is open and runs.
    let mut setup = Client::connect(&socket).unwrap();
    let session = setup
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
        )
        .unwrap()["session"]
        .clone();
    let wait = call_action(
        &mut input,
        &mut output,
        5,
        "session.wait",
        json!({"session": session, "contains": "never", "timeout_ms": 100}),
    );
    assert!(text(&wait).contains("timed_out"), "{wait}");
    assert!(!text(&wait).contains("restart the adapter"), "{wait}");

    drop(input);
    assert!(adapter.wait().unwrap().success());
    setup.call("core.stop", json!({})).ok();
    let _ = daemon.wait();
}

#[test]
fn an_in_band_token_binds_every_wait_and_revoking_it_stops_them() {
    use seyal_core::{limits::Gauges, runtime::Runtime, server};

    let rt = Runtime::new();
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let new_session = || {
        rt.call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
        )
        .unwrap()["session"]
            .clone()
    };
    let (mine, other) = (new_session(), new_session());
    let token = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600,
                   "scopes": ["read", "input"], "sessions": [mine], "hosts": ["h-missing"]}),
        )
        .unwrap();
    let socket = common::unique_socket("mcp-auth");
    let gauges = Arc::new(Gauges::default());
    std::thread::spawn({
        let (rt, socket, gauges) = (rt.clone(), socket.clone(), gauges.clone());
        move || server::serve_new_with(rt, &socket, gauges, || {}).unwrap()
    });
    common::wait_ready(&socket);
    let (mut adapter, mut input, mut output) = real_adapter(&socket);
    let wait = |s: &Value| json!({"session": s, "contains": "never", "timeout_ms": 100});

    let bound = call_action(
        &mut input,
        &mut output,
        1,
        "core.auth",
        json!({"token": token["token"]}),
    );
    assert!(!is_error(&bound), "{bound}");
    assert!(!text(&bound).contains("host.check"), "{bound}");
    // Binding the host target must not add host actions to a newly opened wait lane.
    let host_check = call_action(
        &mut input,
        &mut output,
        8,
        "host.check",
        json!({"host":"h-missing"}),
    );
    assert!(
        is_error(&host_check) && text(&host_check).contains("denied"),
        "{host_check}"
    );
    // A wait runs on a new connection: the token's session list binds it there too.
    let outside = call_action(&mut input, &mut output, 2, "session.wait", wait(&other));
    assert!(is_error(&outside), "{outside}");
    assert!(
        !text(&outside).contains("timed_out"),
        "the wait ran outside the token: {outside}"
    );
    let inside = call_action(&mut input, &mut output, 3, "session.wait", wait(&mine));
    assert!(text(&inside).contains("timed_out"), "{inside}");
    // A command needs `control`, which the token does not grant; nothing is created.
    let before = rt.call("session.list", json!({})).unwrap().to_string();
    let run = json!({"jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"seyal_run_command","arguments":{"command":"true"}}});
    writeln!(input, "{run}").unwrap();
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let run: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(run["id"], 4);
    assert!(is_error(&run), "{run}");
    assert!(text(&run).contains("denied"), "{run}");
    assert_eq!(
        rt.call("session.list", json!({})).unwrap().to_string(),
        before
    );
    // A second token is refused by the adapter itself and closes nothing.
    let again = call_action(
        &mut input,
        &mut output,
        5,
        "core.auth",
        json!({"token": token["token"]}),
    );
    assert!(text(&again).contains("already bound"), "{again}");
    let still = call_action(&mut input, &mut output, 6, "session.wait", wait(&mine));
    assert!(text(&still).contains("timed_out"), "{still}");
    // Revoking the token reaches the waits.
    rt.call("token.revoke", json!({"token_id": token["token_id"]}))
        .unwrap();
    let revoked = call_action(&mut input, &mut output, 7, "session.wait", wait(&mine));
    assert!(is_error(&revoked), "{revoked}");
    assert!(!text(&revoked).contains("timed_out"), "{revoked}");

    drop(input);
    assert!(adapter.wait().unwrap().success());
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn an_input_only_in_band_token_can_run_a_command_on_a_wait_lane() {
    use seyal_core::{limits::Gauges, runtime::Runtime, server};

    let rt = Runtime::new();
    rt.call("settings.set", json!({"key":"mcp.grant", "value":true}))
        .unwrap();
    let shell = || {
        rt.call("session.create", json!({"argv":["/bin/sh", "-i"]}))
            .unwrap()["session"]
            .clone()
    };
    let (mine, other) = (shell(), shell());
    let token = rt
        .call(
            "token.issue",
            json!({"label":"input-only","kind":"agent","subject":"bot",
        "scopes":["input"],"sessions":[mine],"ttl_secs":600}),
        )
        .unwrap();
    let socket = common::unique_socket("mcp-input");
    std::thread::spawn({
        let (rt, socket) = (rt.clone(), socket.clone());
        move || server::serve_new_with(rt, &socket, Arc::new(Gauges::default()), || {}).unwrap()
    });
    common::wait_ready(&socket);
    let (mut adapter, mut input, mut output) = real_adapter(&socket);
    let bound = call_action(
        &mut input,
        &mut output,
        1,
        "core.auth",
        json!({"token":token["token"]}),
    );
    assert!(!is_error(&bound), "{bound}");
    let intersected = call_action(
        &mut input,
        &mut output,
        4,
        "core.restrict",
        json!({"scopes":["read","input","control"],"actions":["session.run"],"target":{"sessions":[mine,other]}}),
    );
    assert!(!is_error(&intersected), "{intersected}");
    let grant: Value = serde_json::from_str(&text(&intersected)).unwrap();
    assert_eq!(grant["scopes"], json!(["input"]), "{grant}");
    assert_eq!(grant["actions"], json!(["session.run"]), "{grant}");
    assert_eq!(grant["target"]["sessions"], json!([mine]), "{grant}");
    let run = |session| json!({"session":session,"command":"echo input-only","timeout_ms":5000});
    let denied = call_action(&mut input, &mut output, 2, "session.run", run(&other));
    assert!(
        is_error(&denied) && text(&denied).contains("denied"),
        "{denied}"
    );
    let allowed = call_action(&mut input, &mut output, 3, "session.run", run(&mine));
    assert!(!is_error(&allowed), "{allowed}");
    let ran: Value = serde_json::from_str(&text(&allowed)).unwrap();
    assert_eq!(ran["timed_out"], false, "{ran}");
    assert!(
        ran["output"]
            .as_str()
            .unwrap()
            .lines()
            .any(|row| row == "input-only"),
        "{ran}"
    );
    drop(input);
    assert!(adapter.wait().unwrap().success());
    rt.shutdown(Duration::from_secs(5));
}

/// #470 through the real adapter and a real daemon: with every MCP wait lane held by callers
/// waiting for an agent, a list and an immediate `agent.cancel {wait_ms: 0}` are answered, and the
/// cancel reaches the agent. This is a cancel request of its own, not `notifications/cancelled`.
/// The adapter and the service use one rule, so a cancel that waits for its effect needs a lane.
#[test]
fn a_list_and_an_immediate_cancel_are_answered_while_agent_waits_hold_every_lane() {
    exercise_quick_calls(1);
}

#[test]
#[ignore = "measures real MCP stdio round trips with every wait lane held"]
fn quick_call_latency_with_all_wait_lanes_occupied() {
    exercise_quick_calls(100);
}

fn exercise_quick_calls(samples: usize) {
    use seyal_core::{limits::Gauges, mcp::MAX_IN_FLIGHT, runtime::Runtime, server};

    let rt = Runtime::new();
    rt.call("settings.set", json!({"key":"mcp.grant", "value":true}))
        .unwrap();
    let ws = rt
        .call("workspace.create", json!({"name": "lanes"}))
        .unwrap()["workspace"]
        .clone();
    let script = "trap 'echo cancel-reached-agent' INT; while :; do sleep 1; done";
    rt.call(
        "agent.start",
        json!({"name": "worker", "argv": ["/bin/sh", "-c", script], "placement": "tab", "workspace": ws}),
    )
    .unwrap();
    let socket = common::unique_socket("mcp-lanes");
    let gauges = Arc::new(Gauges::default());
    std::thread::spawn({
        let (rt, socket, gauges) = (rt.clone(), socket.clone(), gauges.clone());
        move || server::serve_new_with(rt, &socket, gauges, || {}).unwrap()
    });
    common::wait_ready(&socket);
    let (mut adapter, mut input, mut output) = real_adapter(&socket);
    for id in 0..MAX_IN_FLIGHT as u64 {
        let msg = json!({"jsonrpc":"2.0","id":100 + id,"method":"tools/call",
            "params":{"name":"seyal_call","arguments":{"action":"agent.wait",
                "params":{"agents":["worker"],"until":["done"],"timeout_ms":60_000}}}});
        writeln!(input, "{msg}").unwrap();
    }
    let deadline = Instant::now() + BOUND;
    while gauges.in_flight().1 < MAX_IN_FLIGHT {
        assert!(
            Instant::now() < deadline,
            "the waits did not all reach the daemon"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut latencies = Vec::with_capacity(samples);
    for i in 0..samples {
        let at = Instant::now();
        let list = call_action(
            &mut input,
            &mut output,
            1_000 + i as u64,
            "agent.list",
            json!({}),
        );
        latencies.push(at.elapsed());
        assert!(!is_error(&list), "{list}");
        assert_eq!(gauges.in_flight().1, MAX_IN_FLIGHT, "a wait ended early");
    }
    if samples == 100 {
        latencies.sort();
        eprintln!(
            "MCP agent.list: {samples} samples, {MAX_IN_FLIGHT} active waits, p50 {:?}, p99 {:?}, max {:?}",
            latencies[49], latencies[98], latencies[99]
        );
    }
    // Waiting to see the cancel take effect is a wait: every lane is taken.
    let waiting = call_action(
        &mut input,
        &mut output,
        2,
        "agent.cancel",
        json!({"agent":"worker"}),
    );
    assert!(
        waiting["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("wait workers are busy")),
        "{waiting}"
    );
    let cancel = call_action(
        &mut input,
        &mut output,
        3,
        "agent.cancel",
        json!({"agent":"worker","wait_ms":0,"hard":true}),
    );
    assert!(!is_error(&cancel), "{cancel}");
    let deadline = Instant::now() + BOUND;
    while !rt
        .call("agent.read", json!({"agent": "worker"}))
        .is_ok_and(|v| v.to_string().contains("cancel-reached-agent"))
    {
        assert!(
            Instant::now() < deadline,
            "the cancel did not reach the agent"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        gauges.in_flight().1,
        MAX_IN_FLIGHT,
        "the waits were still outstanding"
    );
    drop(input);
    assert!(adapter.wait().unwrap().success());
    rt.shutdown(Duration::from_secs(5));
}
