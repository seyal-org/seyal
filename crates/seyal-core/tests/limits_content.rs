//! F10: content-reading and content-writing actions stay inside their classes over the socket:
//! full-block screens, captures, job output, attachments (chunked both ways), long typed text.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_client::{Client, ClientError};
use seyal_core::{runtime::Runtime, server};
use seyal_protocol::{
    limits::{FrameClass, INPUT_MESSAGE_BYTES, SCREEN_FRAME_BYTES, reply_class},
    screen_sync::b64_encode,
};

fn serve(name: &str) -> (Arc<Runtime>, Client) {
    let rt = Runtime::with_state(Some(common::unique_dir(name).join("layout.json")));
    let sock = common::unique_socket(name);
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    common::wait_ready(&sock);
    (rt, Client::connect(&sock).unwrap())
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn typed(rt: &Arc<Runtime>, s: &str, text: &str) {
    for part in seyal_protocol::limits::split_input(text) {
        rt.call("session.send_text", json!({"session": s, "text": part}))
            .unwrap();
    }
}

fn wire_len(v: &Value) -> usize {
    serde_json::to_vec(&json!({"id": 1, "ok": true, "result": v}))
        .unwrap()
        .len()
}

#[test]
fn content_readers_are_screen_class_and_a_full_block_screen_is_served_over_the_socket() {
    for m in [
        "session.read",
        "agent.read",
        "pane.capture",
        "files.preview",
        "job.output",
        "attachment.get",
        "remote.read_file",
    ] {
        assert_eq!(reply_class(m), FrameClass::Screen, "{m}");
    }
    let (rt, mut c) = serve("lc-screen");
    let s = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-i"], "cols": 400, "rows": 120}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    // The shell must be reading before a long line arrives (a tty cooked-mode queue drops input
    // past 1 KiB): a short command first, waited for.
    typed(&rt, &s, "echo RDY_$((1+1))\n");
    until("the shell to be ready", || {
        rt.call("session.read", json!({"session": &s})).unwrap()["text"]
            .as_str()
            .is_some_and(|t| t.contains("RDY_2"))
    });
    // 400x120 of box-drawing blocks (three bytes each): the TUI-border worst case.
    let line = "\u{2588}".repeat(399);
    typed(
        &rt,
        &s,
        &format!(
            "i=0; while [ $i -lt 130 ]; do printf '%s\\n' '{line}'; i=$((i+1)); done; echo LC_$((1+1))done\n"
        ),
    );
    until("the fill to finish", || {
        rt.call("session.read", json!({"session": &s})).unwrap()["text"]
            .as_str()
            .is_some_and(|t| t.contains("LC_2done"))
    });
    // Over the socket, not just in process: the client enforces the class on receipt.
    let read = c.call("session.read", json!({"session": s})).unwrap();
    eprintln!(
        "session.read bytes {} head {:?}",
        wire_len(&read),
        read.to_string().chars().take(300).collect::<String>()
    );
    assert!(
        wire_len(&read) > seyal_protocol::limits::CONTROL_FRAME_BYTES,
        "this is the case that broke control class"
    );
    assert!(wire_len(&read) < SCREEN_FRAME_BYTES);
    // The shim that wraps session.read is the same class.
    let cap = c
        .call(
            "compat.read",
            json!({"shim": "compat-mux", "argv": ["capture-pane", "-p", "-t", s]}),
        )
        .unwrap();
    assert!(
        wire_len(&cap) > seyal_protocol::limits::CONTROL_FRAME_BYTES
            && wire_len(&cap) < SCREEN_FRAME_BYTES
    );
    let screen = c.call("session.screen", json!({"session": s})).unwrap();
    assert!(wire_len(&screen) < SCREEN_FRAME_BYTES);
    // The largest capture a caller can ask for is clamped to fit.
    for fmt in ["svg", "html", "png", "ansi", "plain"] {
        match c.call(
            "pane.capture",
            json!({"session": s, "format": fmt, "max_bytes": 100_000_000u64}),
        ) {
            Ok(cap) => assert!(
                wire_len(&cap) < SCREEN_FRAME_BYTES,
                "{fmt}: {}",
                wire_len(&cap)
            ),
            // A png of this grid is over the capture's own pixel cap: a typed refusal.
            Err(e) => assert_eq!(
                (fmt, e.kind().unwrap().as_str()),
                ("png", "too_large"),
                "{e}"
            ),
        }
    }
}

#[test]
fn job_output_tails_are_clamped_to_fit_a_reply() {
    let (_rt, mut c) = serve("lc-job");
    let job = c
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", "head -c 3000000 /dev/zero | tr '\\0' '\\t'"]}),
        )
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_owned();
    c.call("job.wait", json!({"job": job, "timeout_ms": 30000}))
        .unwrap();
    // Tabs escape to two bytes each in JSON: an unbounded tail would pass the class.
    let out = c
        .call(
            "job.output",
            json!({"job": job, "tail_bytes": 100_000_000u64}),
        )
        .unwrap();
    assert!(wire_len(&out) < SCREEN_FRAME_BYTES, "{}", wire_len(&out));
    assert!(out["text"].as_str().unwrap().len() <= 512 * 1024);
}

#[test]
fn an_attachment_up_to_its_ceiling_goes_up_and_down_in_chunks_and_over_it_is_refused() {
    let (rt, mut c) = serve("lc-att");
    let max = seyal_core::work::MAX_ATTACHMENT_BYTES;
    // Exactly the ceiling, through bulk, then the same bytes back in pages.
    let data: Vec<u8> = (0..max).map(|i| (i * 7 % 251) as u8).collect();
    let up = |c: &mut Client, data: &[u8], name: &str| -> Result<Value, ClientError> {
        let id = seyal_client::bulk::upload(
            &mut |m, p| {
                c.call(m, p).map_err(|e| match e {
                    ClientError::Service(b) => b,
                    o => seyal_protocol::ErrorBody::new("link", o.to_string()),
                })
            },
            "attachment",
            data,
        )
        .map_err(ClientError::Service)?;
        c.call(
            "attachment.put",
            json!({"name": name, "media_type": "application/octet-stream", "bulk": id}),
        )
    };
    let stored = up(&mut c, &data, "big.bin").unwrap();
    let sha = stored["sha256"].as_str().unwrap().to_owned();
    let (mut got, mut off, mut pages) = (Vec::new(), 0usize, 0);
    loop {
        let r = c
            .call(
                "attachment.get",
                json!({"sha256": sha, "download": true, "offset": off, "length": 100_000_000u64}),
            )
            .unwrap();
        assert!(wire_len(&r) < SCREEN_FRAME_BYTES);
        assert_eq!(r["total"], max);
        let part = seyal_core::work::b64_decode(r["data"].as_str().unwrap()).unwrap();
        assert!(!part.is_empty() && part.len() <= 1024 * 1024);
        off += part.len();
        got.extend_from_slice(&part);
        pages += 1;
        if r["more"] == false {
            break;
        }
    }
    assert_eq!(pages, max.div_ceil(1024 * 1024));
    assert!(got == data, "byte for byte");
    // One byte over the ceiling cannot even be begun; data and bulk together are ambiguous.
    let e = c
        .call(
            "bulk.transfer",
            json!({"op": "begin", "kind": "attachment", "total": max + 1}),
        )
        .unwrap_err();
    assert_eq!(e.kind().unwrap().as_str(), "too_large");
    let id = seyal_client::bulk::upload(&mut |m, p| rt.call(m, p), "attachment", b"abc").unwrap();
    let e = c
        .call("attachment.put", json!({"name": "x", "media_type": "text/plain", "bulk": id, "data": b64_encode(b"abc")}))
        .unwrap_err();
    assert_eq!(e.kind().unwrap().as_str(), "invalid_params");
}

#[test]
fn long_typed_text_is_sent_in_order_not_refused_after_a_side_effect() {
    let (rt, mut c) = serve("lc-typed");
    // pane.new with text over one message: the pane exists once and all of the text is typed.
    let before = rt
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .len();
    let text = "x".repeat(INPUT_MESSAGE_BYTES * 3 + 5);
    let r = c
        .call(
            "pane.new",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"], "text": text}),
        )
        .unwrap();
    assert!(r["pane"].is_string());
    assert_eq!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        before + 1
    );
    // The same text to a session directly is refused in one message, before anything is sent.
    let s = r["session"].as_str().unwrap();
    let e = c
        .call("session.type_text", json!({"session": s, "text": text}))
        .unwrap_err();
    assert_eq!(e.kind().unwrap().as_str(), "too_large");
}

#[test]
fn bulk_transfer_cannot_be_approved_or_scheduled() {
    let (rt, _c) = serve("lc-policy");
    let d = rt
        .call("actions.describe", json!({"action": "bulk.transfer"}))
        .unwrap();
    assert_eq!(d["name"], "bulk.transfer");
    let row = seyal_core::policy::snapshot()["bulk.transfer"].clone();
    assert!(row.contains("approvable=false schedulable=false"), "{row}");
    // Every other input action stays as it was.
    assert!(seyal_core::policy::snapshot()["session.paste"].contains("approvable=true"));
}

#[test]
fn saved_history_is_paged_so_twenty_thousand_lines_arrive_whole() {
    let dir = common::unique_dir("lc-hist");
    let hist = dir.join("more").join("history");
    std::fs::create_dir_all(&hist).unwrap();
    // 20,000 saved lines of a full 400-column screen of blocks (about 1.2 KB each).
    let line = "\u{2588}".repeat(400);
    let lines: Vec<String> = (0..20_000).map(|i| format!("{i:05} {line}")).collect();
    std::fs::write(
        hist.join("s7.json"),
        serde_json::to_vec(&json!({"schema": 1, "saved_at_ms": 1, "lines": lines})).unwrap(),
    )
    .unwrap();
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let sock = common::unique_socket("lc-hist");
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let (mut got, mut pages) = (0usize, 0);
    loop {
        let r = c
            .call(
                "history.get",
                json!({"session": "s7", "offset": got, "limit": 100_000}),
            )
            .unwrap();
        assert!(
            wire_len(&r) < SCREEN_FRAME_BYTES,
            "page of {} bytes",
            wire_len(&r)
        );
        assert_eq!(r["total"], 20_000);
        let page = r["lines"].as_array().unwrap();
        assert!(!page.is_empty());
        assert!(
            page[0].as_str().unwrap().starts_with(&format!("{got:05} ")),
            "in order, none skipped"
        );
        got += page.len();
        pages += 1;
        if r["more"] == false {
            break;
        }
    }
    assert_eq!(got, 20_000);
    assert!(pages >= 5, "{pages} pages");
}

#[test]
fn clamps_say_what_they_did_and_a_zero_length_page_is_refused() {
    let (_rt, mut c) = serve("lc-clamp");
    let job = c
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", "head -c 900000 /dev/zero | tr '\\0' x"]}),
        )
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_owned();
    c.call("job.wait", json!({"job": job, "timeout_ms": 30000}))
        .unwrap();
    let out = c
        .call("job.output", json!({"job": job, "tail_bytes": 900_000}))
        .unwrap();
    assert_eq!(out["truncated"], true);
    assert_eq!(out["tail_bytes"], 512 * 1024);
    assert_eq!(out["text"].as_str().unwrap().len(), 512 * 1024);
    let small = c
        .call("job.output", json!({"job": job, "tail_bytes": 100}))
        .unwrap();
    assert_eq!(
        (small["truncated"].clone(), small["tail_bytes"].clone()),
        (json!(false), json!(100))
    );
    let m = c
        .call(
            "job.match",
            json!({"job": job, "pattern": "xxx", "tail_bytes": 900_000}),
        )
        .unwrap();
    assert_eq!(m["scanned"]["tail_truncated"], true);
    // attachment.get length 0 would never advance a paging loop.
    let stored = c
        .call(
            "attachment.put",
            json!({"name": "a", "media_type": "text/plain", "data": b64_encode(b"abc")}),
        )
        .unwrap();
    let e = c
        .call(
            "attachment.get",
            json!({"sha256": stored["sha256"], "download": true, "length": 0}),
        )
        .unwrap_err();
    assert_eq!(e.kind().unwrap().as_str(), "invalid_params");
}

#[test]
fn a_large_staged_diff_is_served_over_the_socket() {
    let (_rt, mut c) = serve("lc-diff");
    let d = common::unique_dir("lc-diff-repo");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .current_dir(&d)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(d.join("f.txt"), "start\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "one"]);
    let body: String = (0..2500)
        .map(|i| format!("line {i} of a long staged change to f.txt\n"))
        .collect();
    std::fs::write(d.join("f.txt"), body).unwrap();
    git(&["add", "."]);
    let r = c
        .call("changes.get", json!({"path": d.to_string_lossy()}))
        .unwrap();
    assert!(
        wire_len(&r) > seyal_protocol::limits::CONTROL_FRAME_BYTES,
        "{}",
        wire_len(&r)
    );
    assert!(wire_len(&r) < SCREEN_FRAME_BYTES);
}
