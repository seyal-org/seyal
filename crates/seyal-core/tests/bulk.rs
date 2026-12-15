//! Chunked bulk input (F10): ordering, duplicate and missing chunks, totals, cancellation,
//! ownership, disconnect cleanup, and large paste end to end through the socket.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_client::bulk;
use seyal_core::{client::Client, runtime::Runtime, server};
use seyal_protocol::{
    ErrorBody,
    limits::{BULK_CHUNK_BYTES, INPUT_MESSAGE_BYTES},
    screen_sync::b64_encode,
};

fn serve(name: &str) -> (Arc<Runtime>, std::path::PathBuf) {
    let rt = Runtime::with_state(Some(common::unique_dir(name).join("layout.json")));
    let sock = common::unique_socket(name);
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    common::wait_ready(&sock);
    (rt, sock)
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn op(c: &mut Client, v: Value) -> Result<Value, ErrorBody> {
    match c.call("bulk.transfer", v) {
        Ok(v) => Ok(v),
        Err(seyal_client::ClientError::Service(e)) => Err(e),
        Err(e) => panic!("{e}"),
    }
}

fn begin(c: &mut Client, total: usize) -> String {
    op(c, json!({"op": "begin", "kind": "paste", "total": total})).unwrap()["bulk"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn chunk(c: &mut Client, id: &str, seq: u64, data: &[u8]) -> Result<Value, ErrorBody> {
    op(
        c,
        json!({"op": "chunk", "bulk": id, "seq": seq, "data": b64_encode(data)}),
    )
}

#[test]
fn chunks_must_arrive_in_order_without_duplicates_or_holes() {
    let (rt, sock) = serve("bulk-order");
    let mut c = Client::connect(&sock).unwrap();
    let id = begin(&mut c, 6);
    assert_eq!(chunk(&mut c, &id, 0, b"abc").unwrap()["received"], 3);
    // A repeated chunk changes nothing and says so.
    assert_eq!(
        chunk(&mut c, &id, 0, b"abc").unwrap_err().code,
        "duplicate_chunk"
    );
    // A skipped chunk names the one that is missing.
    let e = chunk(&mut c, &id, 2, b"xyz").unwrap_err();
    assert_eq!(e.code, "missing_chunk");
    assert!(e.message.contains("chunk 1"), "{}", e.message);
    // Ending early is refused with the count; the transfer survives and can be completed.
    assert_eq!(
        op(&mut c, json!({"op": "end", "bulk": id}))
            .unwrap_err()
            .code,
        "incomplete"
    );
    assert_eq!(chunk(&mut c, &id, 1, b"def").unwrap()["next"], 2);
    assert_eq!(
        op(&mut c, json!({"op": "end", "bulk": id})).unwrap()["bytes"],
        6
    );
    // After the end nothing more is accepted.
    assert!(chunk(&mut c, &id, 2, b"g").is_err());
    assert_eq!(bulk_count(&rt), 1);
}

fn bulk_count(rt: &Arc<Runtime>) -> usize {
    seyal_core::bulk::open_count(rt)
}

#[test]
fn totals_are_enforced_at_begin_per_chunk_and_across_chunks() {
    let (rt, sock) = serve("bulk-total");
    let mut c = Client::connect(&sock).unwrap();
    let max = seyal_core::bulk::MAX_PASTE_TOTAL;
    // Exactly at the paste ceiling is accepted, one over is refused, zero is invalid.
    let ok = begin(&mut c, max);
    op(&mut c, json!({"op": "cancel", "bulk": ok})).unwrap();
    assert_eq!(
        op(
            &mut c,
            json!({"op": "begin", "kind": "paste", "total": max + 1})
        )
        .unwrap_err()
        .code,
        "too_large"
    );
    assert_eq!(
        op(&mut c, json!({"op": "begin", "kind": "paste", "total": 0}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(
        op(&mut c, json!({"op": "begin", "kind": "movie", "total": 5}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    // A chunk over the chunk size is refused (before it is decoded); exactly at it is accepted.
    let id = begin(&mut c, BULK_CHUNK_BYTES * 2);
    let big = vec![b'a'; BULK_CHUNK_BYTES + 1];
    assert_eq!(chunk(&mut c, &id, 0, &big).unwrap_err().code, "too_large");
    let exact = vec![b'a'; BULK_CHUNK_BYTES];
    assert_eq!(
        chunk(&mut c, &id, 0, &exact).unwrap()["received"],
        BULK_CHUNK_BYTES
    );
    // Chunks that pass the declared total discard the transfer: it fails closed.
    let small = begin(&mut c, 4);
    assert_eq!(
        chunk(&mut c, &small, 0, b"12345").unwrap_err().code,
        "too_large"
    );
    assert_eq!(
        chunk(&mut c, &small, 0, b"1234").unwrap_err().code,
        "not_found"
    );
    assert_eq!(bulk_count(&rt), 1, "only the first transfer is left");
}

#[test]
fn a_client_holds_a_few_transfers_and_cancelling_frees_one() {
    let (_rt, sock) = serve("bulk-budget");
    let mut c = Client::connect(&sock).unwrap();
    let ids: Vec<String> = (0..seyal_core::bulk::MAX_PER_OWNER)
        .map(|_| begin(&mut c, 10))
        .collect();
    assert_eq!(
        op(&mut c, json!({"op": "begin", "kind": "paste", "total": 10}))
            .unwrap_err()
            .code,
        "busy"
    );
    // Another client has its own allowance.
    let mut d = Client::connect(&sock).unwrap();
    begin(&mut d, 10);
    // Cancelling frees an allowance.
    op(&mut c, json!({"op": "cancel", "bulk": ids[0]})).unwrap();
    begin(&mut c, 10);
}

#[test]
fn a_transfer_belongs_to_its_connection_and_is_cleaned_up_when_it_closes() {
    let (rt, sock) = serve("bulk-own");
    let s = rt.call("session.create", json!({"argv": ["cat"]})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut a = Client::connect(&sock).unwrap();
    let id = begin(&mut a, 3);
    chunk(&mut a, &id, 0, b"abc").unwrap();
    op(&mut a, json!({"op": "end", "bulk": id})).unwrap();
    // Another connection can neither extend, end, cancel nor consume it.
    let mut b = Client::connect(&sock).unwrap();
    assert_eq!(chunk(&mut b, &id, 1, b"x").unwrap_err().code, "not_found");
    assert_eq!(
        op(&mut b, json!({"op": "end", "bulk": id}))
            .unwrap_err()
            .code,
        "not_found"
    );
    op(&mut b, json!({"op": "cancel", "bulk": id})).unwrap();
    let e = b
        .call("session.paste", json!({"session": s, "bulk": id}))
        .unwrap_err();
    assert_eq!(
        e.kind().map(|k| k.as_str().to_owned()).as_deref(),
        Some("not_found")
    );
    assert_eq!(bulk_count(&rt), 1, "b's cancel did not touch a's transfer");
    // Disconnecting drops everything the connection left open.
    let id2 = begin(&mut a, 10);
    assert_eq!(bulk_count(&rt), 2);
    drop(a);
    until("the disconnected owner's transfers to be dropped", || {
        bulk_count(&rt) == 0
    });
    let _ = id2;
}

#[test]
fn a_cancelled_or_unfinished_transfer_cannot_be_pasted_and_a_finished_one_only_once() {
    let (rt, sock) = serve("bulk-use");
    let s = rt.call("session.create", json!({"argv": ["cat"]})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut c = Client::connect(&sock).unwrap();
    let id = begin(&mut c, 3);
    chunk(&mut c, &id, 0, b"abc").unwrap();
    // Not ended yet.
    assert_eq!(
        c.call("session.paste", json!({"session": s, "bulk": id}))
            .unwrap_err()
            .kind()
            .unwrap()
            .as_str(),
        "incomplete"
    );
    op(&mut c, json!({"op": "end", "bulk": id})).unwrap();
    // Text and bulk together are ambiguous.
    assert!(
        c.call(
            "session.paste",
            json!({"session": s, "bulk": id, "text": "x"})
        )
        .is_err()
    );
    let r = c
        .call(
            "session.paste",
            json!({"session": s, "bulk": id, "confirm": true}),
        )
        .unwrap();
    assert_eq!(r["bytes"], 3);
    // Consumed: gone.
    assert_eq!(
        c.call("session.paste", json!({"session": s, "bulk": id}))
            .unwrap_err()
            .kind()
            .unwrap()
            .as_str(),
        "not_found"
    );
    // Cancelled: gone.
    let id2 = begin(&mut c, 3);
    op(&mut c, json!({"op": "cancel", "bulk": id2})).unwrap();
    assert_eq!(
        chunk(&mut c, &id2, 0, b"abc").unwrap_err().code,
        "not_found"
    );
    assert_eq!(bulk_count(&rt), 0);
}

/// 80-column lines ending in a marker, `bytes` long in all.
fn paste_text(bytes: usize, marker: &str) -> String {
    let mut t = String::with_capacity(bytes);
    let line = format!("{}\n", "0123456789".repeat(7) + "012345678");
    while t.len() + line.len() + marker.len() + 1 < bytes {
        t.push_str(&line);
    }
    while t.len() + marker.len() < bytes {
        t.push('p');
    }
    t.push_str(marker);
    assert_eq!(t.len(), bytes);
    t
}

#[test]
fn a_paste_at_the_paste_ceiling_goes_through_the_socket_in_chunks_end_to_end() {
    let (rt, sock) = serve("bulk-e2e");
    let out = common::unique_dir("bulk-e2e-out").join("pasted");
    let n = seyal_core::bulk::MAX_PASTE_TOTAL;
    // A raw-mode receiver that counts every byte (a canonical-mode tty may drop long input).
    let script = format!(
        "stty raw -echo; echo READY; head -c {n} > {f}; echo GOT=$(wc -c < {f})=END",
        f = out.display()
    );
    let s = rt
        .call("session.create", json!({"argv": ["/bin/sh", "-c", script]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    until("the receiver to be ready", || {
        rt.call("session.read", json!({"session": s})).unwrap()["text"]
            .as_str()
            .is_some_and(|t| t.contains("READY"))
    });
    let mut c = Client::connect(&sock).unwrap();
    let text = paste_text(n, "ENDMARK-1");
    let mut calls = 0;
    let r = bulk::paste(
        &mut |m, p| {
            calls += 1;
            c.call(m, p).map_err(|e| match e {
                seyal_client::ClientError::Service(b) => b,
                other => ErrorBody::new("link", other.to_string()),
            })
        },
        &s,
        &text,
        true,
    )
    .unwrap();
    assert_eq!(r["bytes"], text.len());
    assert!(
        calls > text.len() / BULK_CHUNK_BYTES,
        "{calls} calls: it really was chunked"
    );
    until("every pasted byte to reach the program", || {
        rt.call("session.read", json!({"session": s})).unwrap()["text"]
            .as_str()
            .is_some_and(|t| t.contains(&format!("{n}=END")))
    });
    // A terminal paste sends line ends as carriage returns; the bytes are otherwise the paste.
    let got = std::fs::read(&out).unwrap();
    assert_eq!(got.len(), n);
    assert_eq!(got, text.replace('\n', "\r").as_bytes(), "byte for byte");
    assert_eq!(bulk_count(&rt), 0);
}

#[test]
fn a_paste_over_the_ceiling_is_refused_at_begin_and_nothing_is_kept() {
    let (rt, sock) = serve("bulk-over");
    let s = rt.call("session.create", json!({"argv": ["cat"]})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut c = Client::connect(&sock).unwrap();
    let text = paste_text(seyal_core::bulk::MAX_PASTE_TOTAL + 1, "X");
    let e = bulk::paste(
        &mut |m, p| {
            c.call(m, p).map_err(|e| match e {
                seyal_client::ClientError::Service(b) => b,
                other => ErrorBody::new("link", other.to_string()),
            })
        },
        &s,
        &text,
        true,
    )
    .unwrap_err();
    assert_eq!(e.code, "too_large");
    assert_eq!(bulk_count(&rt), 0);
}

#[test]
fn a_failed_upload_is_cancelled_by_the_helper_and_small_input_stays_a_single_call() {
    let (rt, _sock) = serve("bulk-helper");
    let s = rt.call("session.create", json!({"argv": ["cat"]})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    // Fails on the third chunk: the helper cancels what it began.
    let mut seen: Vec<String> = vec![];
    let mut n = 0;
    let rt2 = rt.clone();
    let err = bulk::upload(
        &mut |m, p| {
            seen.push(p["op"].as_str().unwrap_or(m).to_owned());
            n += 1;
            if p["op"] == "chunk" && p["seq"] == 2 {
                return Err(ErrorBody::new("link", "dropped"));
            }
            rt2.call(m, p)
        },
        "paste",
        &vec![b'q'; BULK_CHUNK_BYTES * 4],
    )
    .unwrap_err();
    assert_eq!(err.code, "link");
    assert_eq!(seen.last().map(String::as_str), Some("cancel"));
    assert_eq!(bulk_count(&rt), 0);
    // At or under one message: one session.paste, no transfer.
    let mut methods = vec![];
    let _ = bulk::paste(
        &mut |m, p| {
            methods.push(m.to_owned());
            rt.call(m, p)
        },
        &s,
        &"s".repeat(INPUT_MESSAGE_BYTES),
        true,
    );
    assert_eq!(methods, ["session.paste"]);
}

#[test]
fn the_transfer_ceilings_are_the_consumers_ceilings() {
    assert_eq!(
        seyal_core::bulk::MAX_ATTACHMENT_TOTAL,
        seyal_core::work::MAX_ATTACHMENT_BYTES
    );
    // The paste ceiling is what `session.paste` has always accepted: 1 MiB (refused at begin
    // above it, asserted by `a_paste_over_the_ceiling_is_refused_at_begin_and_nothing_is_kept`).
    assert_eq!(seyal_core::bulk::MAX_PASTE_TOTAL, 1024 * 1024);
}
