//! CONN-005 (#450) against a REAL sshd (docker; local only, no CI workflow runs it): a dynamic
//! (SOCKS) forward carries a real HTTP request, closing it or disconnecting frees the local port,
//! an auto-start rule opens on connect and closes on disconnect, a taken port opens nothing, and
//! none of it runs a command on the remote (every sshd session is logged by the harness wrapper;
//! forwards are channels of the existing connection, not sessions).
mod common;
#[path = "common/live_sshd.rs"]
mod live_sshd;

use std::{
    io::{Read, Write},
    net::TcpStream,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use live_sshd::Live;
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

/// The port of the HTTP responder inside the container (its loopback only).
const WEB_PORT: u16 = 8000;
const BODY: &str = "seyal-socks-ok";

fn live() -> Option<&'static Live> {
    static L: OnceLock<Option<Live>> = OnceLock::new();
    L.get_or_init(|| {
        let l = live_sshd::start(&[], true)?;
        // A tiny HTTP responder on the container's loopback, started by docker (not over ssh,
        // so it is not in the session log).
        let resp = l.dir.join("resp.sh");
        std::fs::write(
            &resp,
            format!(
                "#!/bin/sh\nread -r line\nprintf 'HTTP/1.0 200 OK\\r\\nContent-Length: {}\\r\\n\\r\\n{BODY}'\n",
                BODY.len()
            ),
        )
        .ok()?;
        live_sshd::sh(
            "docker",
            &["cp", resp.to_str()?, &format!("{}:/tmp/resp.sh", l.cname)],
        )?;
        l.remote("chmod 755 /tmp/resp.sh");
        live_sshd::sh(
            "docker",
            &[
                "exec",
                "-d",
                &l.cname,
                "socat",
                &format!("TCP-LISTEN:{WEB_PORT},bind=127.0.0.1,fork,reuseaddr"),
                "EXEC:/tmp/resp.sh",
            ],
        )?;
        // Wait until it listens (checked from inside the container).
        let end = Instant::now() + Duration::from_secs(10);
        while l.remote(&format!("ss -Htln | grep -c ':{WEB_PORT} '")) != "1" {
            if Instant::now() > end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Some(l)
    })
    .as_ref()
}

macro_rules! need_live {
    () => {
        match live() {
            Some(l) => l,
            None => {
                common::skipped("docker/sshd unavailable: this live ssh test verified nothing");
                return;
            }
        }
    };
}

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("sylf-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
        && TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(200),
        )
        .is_err()
}

/// GET / on 127.0.0.1:`target` as seen from the ssh server, through the SOCKS5 proxy on
/// 127.0.0.1:`socks` (RFC 1928, no authentication). Returns the whole reply.
fn http_via_socks(socks: u16, target: u16) -> std::io::Result<String> {
    let mut s = TcpStream::connect(("127.0.0.1", socks))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.write_all(&[5, 1, 0])?;
    let mut hello = [0u8; 2];
    s.read_exact(&mut hello)?;
    assert_eq!(hello, [5, 0], "the proxy accepts no-authentication");
    let [hi, lo] = target.to_be_bytes();
    s.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, hi, lo])?;
    let mut reply = [0u8; 10];
    s.read_exact(&mut reply)?;
    if reply[1] != 0 {
        return Err(std::io::Error::other(format!(
            "SOCKS connect refused: {}",
            reply[1]
        )));
    }
    s.write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

#[test]
fn live_socks_forward_carries_http_frees_its_port_and_runs_no_remote_command() {
    let l = need_live!();
    let (r, _d) = rt("socks");
    let before = l.exec_log().len();
    let h = ok(&r, "host.add", json!({"label": "fw", "host": "livebox"}))["host_id"]
        .as_str()
        .unwrap()
        .to_string();

    // An auto-start SOCKS rule opens with the explicit connect.
    let p1 = free_port();
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "dynamic", "listen_port": p1, "auto_start": true, "label": "socks"}),
    );
    let c = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(c["state"], "connected", "{c}");
    assert_eq!(c["forwards"][0]["state"], "open", "{c}");
    let reply = http_via_socks(p1, WEB_PORT).expect("HTTP through the SOCKS forward");
    assert!(reply.starts_with("HTTP/1.0 200"), "{reply}");
    assert!(reply.ends_with(BODY), "{reply}");

    // An ad hoc dynamic forward works too, and closing it frees its port.
    let p2 = free_port();
    let f = ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "dynamic", "listen_port": p2}),
    );
    assert_eq!(f["listening_observed"], true, "{f}");
    assert!(http_via_socks(p2, WEB_PORT).unwrap().ends_with(BODY));
    ok(&r, "forward.close", json!({"forward_id": f["forward_id"]}));
    wait_until("the closed forward's port to be free", 10, || port_free(p2));

    // A port something else holds is a typed error, and nothing half-opens.
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p3 = busy.local_addr().unwrap().port();
    let e = r
        .call(
            "forward.open",
            json!({"host_id": h, "direction": "dynamic", "listen_port": p3}),
        )
        .unwrap_err();
    assert_eq!(e.code, "port_in_use", "{}", e.message);
    assert_eq!(
        ok(&r, "forward.list", json!({"host_id": h}))
            .as_array()
            .unwrap()
            .len(),
        1,
        "only the auto-start forward is open"
    );
    drop(busy);

    // Disconnecting closes the auto-start forward and frees its port.
    ok(&r, "host.disconnect", json!({"host_id": h}));
    wait_until("the auto-start forward's port to be free", 10, || {
        port_free(p1)
    });
    assert!(http_via_socks(p1, WEB_PORT).is_err());
    assert_eq!(
        ok(&r, "forward.rule_list", json!({"host_id": h}))[0]["state"],
        "closed"
    );

    // No session was started on the server: forwards are channels of the connection.
    let after = l.exec_log();
    assert_eq!(
        after.len(),
        before,
        "a forward ran something remotely: {:?}",
        &after[before..]
    );
}
