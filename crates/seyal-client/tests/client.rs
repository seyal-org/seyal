//! The typed client against scripted services: typed errors, negotiation checks, and an event
//! subscription that resumes after a dropped connection. The real service is exercised in
//! crates/seyal-core/tests/typed_client_consistency.rs.

use std::{
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use serde_json::{Value, json};
use seyal_client::{Calls, Client, ClientError, EventSubscription};
use seyal_protocol::{
    Cursor, ErrorBody, ErrorCode, Frame, Hello, Response, read_frame, write_frame,
};

fn socket() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "sc-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    // The client refuses a socket directory open to group or others; the default mode follows the
    // umask (775 on Ubuntu), so set it.
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d.join("s")
}

/// A scripted service. `handler(connection_number, request)` returns the reply, or `None` to
/// close that connection.
fn service(
    handler: impl Fn(usize, &str, &Value) -> Option<Result<Value, ErrorBody>> + Send + Sync + 'static,
) -> PathBuf {
    let path = socket();
    let listener = UnixListener::bind(&path).unwrap();
    let handler = Arc::new(handler);
    thread::spawn(move || {
        for (n, conn) in listener.incoming().enumerate() {
            let (Ok(mut conn), h) = (conn, handler.clone()) else {
                continue;
            };
            thread::spawn(move || {
                while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                    let Some(out) = h(n, &q.method, &q.params) else {
                        return;
                    };
                    let r = match out {
                        Ok(v) => Response::success(q.id, v),
                        Err(e) => Response::failure(q.id, e),
                    };
                    if write_frame(&mut conn, &r).is_err() {
                        return;
                    }
                }
            });
        }
    });
    path
}

fn ev(seq: u64) -> Value {
    json!({"seq": seq, "kind": "k", "data": {}})
}

#[test]
fn service_errors_keep_their_stable_code_and_link_errors_are_distinct() {
    let path = service(|_, m, _| match m {
        "ok" => Some(Ok(json!({"x": 1}))),
        "denied" => Some(Err(ErrorBody::new("denied", "no"))),
        "brand_new_code" => Some(Err(ErrorBody::new("brand_new_code", "from the future"))),
        _ => None, // closes the connection
    });
    let mut c = Client::connect(&path).unwrap();
    assert_eq!(c.call("ok", json!({})).unwrap()["x"], 1);
    let e = c.call("denied", json!({})).unwrap_err();
    assert_eq!(e.kind(), Some(ErrorCode::Denied));
    assert_eq!(e.to_string(), "denied: no", "Display is `code: message`");
    assert_eq!(
        c.call("brand_new_code", json!({})).unwrap_err().kind(),
        Some(ErrorCode::Other("brand_new_code".into()))
    );
    // call_checked keeps the service's error apart from link failures.
    assert!(c.call_checked("denied", json!({})).unwrap().is_err());
    let e = c.call_checked("hang_up", json!({})).unwrap_err();
    assert!(e.is_link() && e.kind().is_none(), "{e}");
    assert!(matches!(
        Client::connect(&socket()),
        Err(ClientError::Connect(_))
    ));
}

#[test]
fn typed_calls_reject_a_result_of_the_wrong_shape_and_tolerate_extra_fields() {
    let path = service(|_, m, _| match m {
        "core.info" => Some(Ok(
            json!({"name": "svc", "version": "9", "protocol": 1, "added_later": [1], "features": ["a"]}),
        )),
        _ => Some(Ok(json!("not an object"))),
    });
    let mut c = Client::connect(&path).unwrap();
    let info = c.info().unwrap();
    assert_eq!(
        (info.name.as_str(), info.protocol, info.features.len()),
        ("svc", 1, 1)
    );
    assert_eq!(info.min_protocol, 0, "an absent additive field defaults");
    #[derive(serde::Deserialize, Debug)]
    struct Shape {
        _n: u32,
    }
    let e = c
        .call_typed::<_, Shape>("anything", &json!({}))
        .unwrap_err();
    assert!(matches!(e, ClientError::Malformed(_)), "{e}");
    // The escape hatch hands back the raw value for an action this build has no type for.
    assert_eq!(
        c.call("unknown.future.action", json!({"x": 1})).unwrap(),
        json!("not an object")
    );
}

#[test]
fn hello_accepts_only_a_selection_inside_the_clients_range() {
    let path = service(|_, m, p| {
        assert_eq!(m, "core.hello");
        match p["protocol"].as_u64() {
            Some(2) => Some(Ok(json!({"negotiated": 5}))), // a service selecting out of range
            Some(1) => Some(Ok(json!({"negotiated": 1, "later": true}))),
            _ => Some(Err(ErrorBody::new("incompatible_protocol", "no"))),
        }
    });
    assert_eq!(
        Client::connect(&path)
            .unwrap()
            .hello(&Hello::new(1, 1))
            .unwrap(),
        1
    );
    let e = Client::connect(&path)
        .unwrap()
        .hello(&Hello::new(1, 2))
        .unwrap_err();
    assert!(
        matches!(&e, ClientError::Negotiation(n) if n.code == ErrorCode::IncompatibleProtocol),
        "{e}"
    );
    let e = Client::connect(&path)
        .unwrap()
        .hello(&Hello::new(8, 9))
        .unwrap_err();
    assert_eq!(e.kind(), Some(ErrorCode::IncompatibleProtocol));
}

#[test]
fn connect_negotiated_refuses_an_older_or_newer_service_before_any_request() {
    // A stand-in older service (speaks 1..=1), a newer one (2..=3) and a matching one.
    for (min, max, ok) in [(1, 1, true), (2, 3, false), (0, 0, false)] {
        let path = service(move |_, m, p| {
            assert_eq!(m, "core.hello", "a request other than hello was sent");
            let offer = seyal_protocol::version::Offer {
                min,
                max,
                features: &[],
            };
            Some(
                Hello::from_params(p)
                    .and_then(|h| {
                        seyal_protocol::version::negotiate(&offer, &h).map_err(ErrorBody::from)
                    })
                    .map(|v| json!({"negotiated": v})),
            )
        });
        let got = Client::connect_negotiated(&path, &Hello::new(1, 1));
        if ok {
            assert!(got.is_ok());
        } else {
            let e = got.err().unwrap();
            assert_eq!(e.kind(), Some(ErrorCode::IncompatibleProtocol), "{e}");
            assert!(e.to_string().contains("upgrade"), "{e}");
        }
    }
}

#[test]
fn a_subscription_resumes_from_the_acknowledged_sequence_after_a_drop() {
    let seen = Arc::new(Mutex::new(Vec::<(usize, Value)>::new()));
    let log = seen.clone();
    let path = service(move |conn, m, p| match m {
        "core.hello" => Some(Ok(json!({"negotiated": 1}))),
        "events.poll" => {
            log.lock().unwrap().push((conn, p.clone()));
            let after = p["after"].as_u64().unwrap();
            let events: Vec<Value> = (after + 1..=after + 3).map(ev).collect();
            Some(Ok(
                json!({"events": events, "last_seq": after + 3, "boot": "b1"}),
            ))
        }
        _ => None,
    });
    let mut sub = EventSubscription::new(&path, 1, 1);
    let a = sub.poll(0).unwrap();
    assert!(a.reconnected && !a.gap);
    assert_eq!(
        a.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    sub.disconnect();
    let b = sub.poll(0).unwrap();
    assert!(b.reconnected, "a new connection was made");
    assert_eq!(
        b.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [4, 5, 6],
        "no loss, no repeat"
    );
    let log = seen.lock().unwrap();
    assert_eq!(log[1].0, 1, "second poll came on the second connection");
    assert_eq!(
        (log[1].1["after"].clone(), log[1].1["boot"].clone()),
        (json!(3), json!("b1")),
        "resume params carry the ack and boot"
    );
}

#[test]
fn a_dropped_link_keeps_the_cursor_and_the_next_poll_recovers() {
    let polls = Arc::new(AtomicU64::new(0));
    let n = polls.clone();
    let path = service(move |_, m, p| match m {
        "core.hello" => Some(Ok(json!({"negotiated": 1}))),
        "events.poll" if n.fetch_add(1, Ordering::SeqCst) == 1 => None, // drop mid-call
        "events.poll" => {
            let after = p["after"].as_u64().unwrap();
            Some(Ok(
                json!({"events": [ev(after + 1)], "last_seq": after + 1, "boot": "b"}),
            ))
        }
        _ => None,
    });
    let mut sub = EventSubscription::new(&path, 1, 1);
    assert_eq!(sub.poll(0).unwrap().events[0].seq, 1);
    let e = sub.poll(0).unwrap_err();
    assert!(e.is_link(), "{e}");
    assert_eq!(
        sub.cursor().last,
        1,
        "nothing was acknowledged by the failed poll"
    );
    assert_eq!(
        sub.poll(0).unwrap().events[0].seq,
        2,
        "resumes right after the ack"
    );
}

#[test]
fn a_reconnect_to_an_incompatible_service_never_polls() {
    let polled = Arc::new(AtomicU64::new(0));
    let p = polled.clone();
    let path = service(move |conn, m, _| match (conn, m) {
        (0, "core.hello") => Some(Ok(json!({"negotiated": 1}))),
        (0, "events.poll") => Some(Ok(json!({"events": [ev(1)], "last_seq": 1, "boot": "b"}))),
        (_, "core.hello") => Some(Err(ErrorBody::new("incompatible_protocol", "upgrade"))),
        _ => {
            p.fetch_add(1, Ordering::SeqCst);
            Some(Ok(json!({"events": [], "last_seq": 1, "boot": "b"})))
        }
    });
    let mut sub = EventSubscription::new(&path, 1, 1);
    sub.poll(0).unwrap();
    sub.disconnect();
    let e = sub.poll(0).unwrap_err();
    assert_eq!(e.kind(), Some(ErrorCode::IncompatibleProtocol));
    assert_eq!(
        polled.load(Ordering::SeqCst),
        0,
        "no request went out on the un-negotiated connection"
    );
    // And it keeps refusing rather than falling back to an implicit version.
    assert!(sub.poll(0).is_err());
    assert_eq!(polled.load(Ordering::SeqCst), 0);
}

#[test]
fn subscription_gaps_and_refused_results_are_typed() {
    // Poll 1: events. Poll 2: restarted gap. Poll 3: a result that would silently rewind.
    let step = Arc::new(AtomicU64::new(0));
    let path = service(move |_, m, _| match m {
        "core.hello" => Some(Ok(json!({"negotiated": 1}))),
        _ => Some(Ok(match step.fetch_add(1, Ordering::SeqCst) {
            0 => json!({"events": [ev(7), ev(8)], "last_seq": 8, "boot": "b1"}),
            1 => {
                json!({"events": [], "last_seq": 2, "boot": "b2", "gap": true, "gap_reason": "restarted"})
            }
            _ => json!({"events": [], "last_seq": 1, "boot": "b2"}),
        })),
    });
    let mut sub = EventSubscription::new(&path, 1, 1);
    assert_eq!(sub.poll(0).unwrap().events.len(), 2);
    let g = sub.poll(0).unwrap();
    assert!(g.gap && g.events.is_empty());
    assert_eq!(
        sub.cursor(),
        &Cursor {
            last: 2,
            boot: Some("b2".into())
        }
    );
    let e = sub.poll(0).unwrap_err();
    assert!(matches!(e, ClientError::Cursor(_)), "{e}");
    assert_eq!(
        sub.cursor().last,
        2,
        "the refused result did not move the cursor"
    );
}

#[test]
fn bare_list_and_object_poll_forms_both_read_as_event_polls() {
    let path = service(|_, m, p| match m {
        "events.poll" if p["after"] == 0 => Some(Ok(json!([ev(1), ev(2)]))),
        _ => Some(Ok(json!({"events": [ev(3)], "last_seq": 3, "boot": "b"}))),
    });
    let mut c = Client::connect(&path).unwrap();
    let mut cur = Cursor::default();
    let a = c.events_poll(&cur, 0, None).unwrap();
    cur.apply_poll(&a).unwrap();
    assert_eq!(cur.last, 2);
    let b = c.events_poll(&cur, 0, Some(10)).unwrap();
    assert_eq!(cur.apply_poll(&b).unwrap().fresh[0].seq, 3);
}

#[test]
fn an_oversized_request_reports_its_real_size_and_the_limit() {
    let path = service(|_, _, _| Some(Ok(json!(1))));
    let mut c = Client::connect(&path).unwrap();
    let limit = seyal_protocol::limits::CONTROL_FRAME_BYTES;
    // The client sends no request the service would refuse: the same named limit on both sides.
    let big = "x".repeat(limit);
    match c.call_checked("m", json!({"big": big})).unwrap_err() {
        ClientError::Frame(seyal_protocol::FrameError::TooLarge { len, max }) => {
            assert!(len > max && max == limit, "{len} {max}");
        }
        other => panic!("{other:?}"),
    }
    // Nothing was sent, so the connection still works.
    assert_eq!(c.call("m", json!({})).unwrap(), json!(1));
}

#[test]
fn a_malformed_hello_reply_is_malformed_and_required_features_must_be_confirmed() {
    let path = service(|_, _, p| match p["protocol"].as_u64() {
        Some(1) => Some(Ok(json!({"protocol": 1}))), // no `negotiated`
        _ => Some(Ok(json!({"negotiated": 2, "features": ["a"]}))),
    });
    let e = Client::connect(&path)
        .unwrap()
        .hello(&Hello::new(1, 1))
        .unwrap_err();
    assert!(matches!(e, ClientError::Malformed(_)), "{e}");
    let mut h = Hello::new(1, 2);
    h.require = vec!["a".into()];
    assert_eq!(Client::connect(&path).unwrap().hello(&h).unwrap(), 2);
    h.require = vec!["a".into(), "b".into()];
    let e = Client::connect(&path).unwrap().hello(&h).unwrap_err();
    assert_eq!(e.kind(), Some(ErrorCode::MissingFeature));
}

#[test]
fn a_silent_service_cannot_block_a_poll_forever() {
    let path = service(|_, m, _| match m {
        "core.hello" => Some(Ok(json!({"negotiated": 1}))),
        _ => {
            std::thread::sleep(std::time::Duration::from_secs(5)); // never answers in time
            None
        }
    });
    let ms = std::time::Duration::from_millis;
    let mut sub = EventSubscription::new(&path, 1, 1).with_timing(ms(150), ms(10), ms(50));
    let t = std::time::Instant::now();
    let e = sub.poll(0).unwrap_err();
    assert!(e.is_link(), "{e}");
    assert!(
        t.elapsed() < std::time::Duration::from_secs(3),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn polling_a_down_service_backs_off_instead_of_spinning() {
    let ms = std::time::Duration::from_millis;
    let mut sub = EventSubscription::new(&socket(), 1, 1).with_timing(ms(100), ms(40), ms(160));
    let t = std::time::Instant::now();
    for _ in 0..5 {
        assert!(matches!(sub.poll(0).unwrap_err(), ClientError::Connect(_)));
    }
    // Waits before attempts 2..5: 40 + 80 + 160 + 160 ms.
    assert!(t.elapsed() >= ms(440), "{:?}", t.elapsed());
}

#[test]
fn a_lost_reply_is_an_unknown_outcome_and_is_never_replayed() {
    let runs = Arc::new(AtomicU64::new(0));
    let r2 = runs.clone();
    let path = service(move |_, m, _| match m {
        // Executes, then the connection drops before the reply is written.
        "job.start" => {
            r2.fetch_add(1, Ordering::SeqCst);
            None
        }
        "denied" => Some(Err(ErrorBody::new("denied", "no"))),
        _ => Some(Ok(json!({}))),
    });
    let mut c = Client::connect(&path).unwrap();
    let e = c.call("job.start", json!({"argv": ["x"]})).unwrap_err();
    assert!(e.outcome_unknown() && e.is_link(), "{e}");
    assert!(e.to_string().contains("may have run"));
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the client did not send it again"
    );
    // A definite service error and a refused connection are not "unknown".
    let mut c = Client::connect(&path).unwrap();
    assert!(!c.call("denied", json!({})).unwrap_err().outcome_unknown());
    assert!(!matches!(Client::connect(&socket()), Err(e) if e.outcome_unknown()));
    // A reply that never comes within the bound is unknown too.
    let hang = socket();
    let l = UnixListener::bind(&hang).unwrap();
    let t = thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let _ = read_frame(&mut s); // read the request, never answer; held until the client leaves
        let _ = read_frame(&mut s);
    });
    let mut c = Client::connect(&hang).unwrap();
    c.set_reply_timeout(Some(std::time::Duration::from_millis(100)))
        .unwrap();
    assert!(
        c.call("job.start", json!({}))
            .unwrap_err()
            .outcome_unknown()
    );
    drop(c);
    t.join().unwrap();
}

#[test]
fn a_user_input_message_over_its_limit_is_refused_by_the_sender_with_the_services_error() {
    let seen = Arc::new(Mutex::new(0));
    let s2 = seen.clone();
    let path = service(move |_, _, _| {
        *s2.lock().unwrap() += 1;
        Some(Ok(json!({"sent": true})))
    });
    let mut c = Client::connect(&path).unwrap();
    let at = "a".repeat(seyal_protocol::limits::INPUT_MESSAGE_BYTES);
    let over = "a".repeat(seyal_protocol::limits::INPUT_MESSAGE_BYTES + 1);
    assert!(
        c.call("session.paste", json!({"session": "s", "text": at}))
            .is_ok()
    );
    let e = c
        .call("session.paste", json!({"session": "s", "text": over}))
        .unwrap_err();
    assert_eq!(e.kind(), Some(ErrorCode::TooLarge));
    assert!(e.to_string().contains("bulk.transfer"));
    assert_eq!(
        *seen.lock().unwrap(),
        1,
        "the oversized input was never sent"
    );
}

/// A service that answers with a frame header declaring `declared` bytes of body.
fn big_header_service(declared: u32) -> PathBuf {
    use std::io::Write;
    let path = socket();
    let listener = UnixListener::bind(&path).unwrap();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            thread::spawn(move || {
                while let Ok(Some(Frame::Request(_))) = read_frame(&mut conn) {
                    if conn.write_all(&declared.to_be_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    path
}

#[test]
fn a_reply_over_its_class_limit_is_refused_by_header_and_the_connection_is_not_reused() {
    use seyal_protocol::limits::{CONTROL_FRAME_BYTES, METADATA_FRAME_BYTES, SCREEN_FRAME_BYTES};
    // A control reply may not pass 64 KiB, a metadata one 512 KiB, a screen one 4 MiB: the same
    // named limits the service applies when it sends.
    for (method, limit) in [
        ("core.info", CONTROL_FRAME_BYTES),
        ("layout.get", METADATA_FRAME_BYTES),
        ("diagnostics.bundle", METADATA_FRAME_BYTES),
        ("app.diagnostics", METADATA_FRAME_BYTES),
        ("screen.sync", SCREEN_FRAME_BYTES),
    ] {
        let path = big_header_service(limit as u32 + 1);
        let mut c = Client::connect(&path).unwrap();
        match c.call_checked(method, json!({})).unwrap_err() {
            ClientError::Frame(seyal_protocol::FrameError::TooLarge { len, max }) => {
                assert_eq!((len, max), (limit + 1, limit), "{method}");
            }
            other => panic!("{method}: {other:?}"),
        }
        // The stream is out of step now: it is not used again.
        let e = c.call_checked("core.info", json!({})).unwrap_err();
        assert!(e.is_link(), "{e}");
    }
}

#[test]
fn a_silent_service_ends_a_call_at_its_reply_deadline() {
    let path = service(|_, _, _| {
        thread::sleep(std::time::Duration::from_secs(5));
        Some(Ok(json!(1)))
    });
    let mut c = Client::connect(&path).unwrap();
    c.set_reply_timeout(Some(std::time::Duration::from_millis(100)))
        .unwrap();
    let t = std::time::Instant::now();
    let e = c.call_checked("m", json!({})).unwrap_err();
    assert!(e.is_link(), "{e}");
    assert!(t.elapsed() < std::time::Duration::from_secs(4));
}

/// At its connection cap the service writes `busy` (id 0) and closes. The client's own write can
/// then fail first (EPIPE on Linux); the queued reply is still the answer, typed.
#[test]
fn a_busy_refusal_queued_before_the_close_is_the_error_not_a_broken_pipe() {
    let path = socket();
    let listener = UnixListener::bind(&path).unwrap();
    let (closed_tx, closed_rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        write_frame(
            &mut conn,
            &Response::failure(
                0,
                ErrorBody::new("busy", "the service holds 96 connections"),
            ),
        )
        .unwrap();
        drop(conn);
        closed_tx.send(()).unwrap();
    });
    let mut c = Client::connect(&path).unwrap();
    closed_rx.recv().unwrap(); // the peer is gone before the first request is written
    let e = c.call("core.info", json!({})).unwrap_err();
    assert_eq!(e.kind(), Some(ErrorCode::Busy), "{e}");
}
