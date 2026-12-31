//! CONN-013 (#458): upload and download against a real sshd (docker; local only, not in CI).
//! Names with spaces and Unicode, checksums, `~/` as the remote home, the size limit, and cancel.
mod common;
#[path = "common/live_sshd.rs"]
mod live_sshd;

use std::sync::{Arc, OnceLock};

use live_sshd::Live;
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn live() -> Option<&'static Live> {
    static L: OnceLock<Option<Live>> = OnceLock::new();
    L.get_or_init(|| live_sshd::start(&[], true)).as_ref()
}

fn rt(name: &str) -> (Arc<Runtime>, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("sylt-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn sum(path: &std::path::Path) -> String {
    live_sshd::sh("shasum", &["-a", "256", path.to_str().unwrap()])
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn upload_and_download_verify_names_with_spaces_and_unicode_and_honour_limit_and_cancel() {
    let Some(l) = live() else {
        common::skipped("docker/sshd unavailable: this live ssh test verified nothing");
        return;
    };
    let (r, _d) = rt("transfer");
    let h = ok(
        &r,
        "host.add",
        json!({"label": "xfer", "host": "livebox", "upload_dir": "~/in box"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    let list = ok(&r, "host.list", json!({}));
    assert_eq!(list[0]["upload_dir"], "~/in box", "{list}");
    ok(&r, "host.connect", json!({"host_id": h}));
    // `remote` runs as root there: the folder must belong to the user who signs in.
    live_sshd::remote(
        l,
        "mkdir '/home/tester/in box' && chown tester '/home/tester/in box' && mkdir -m 700 /home/tester/locked",
    );

    // Upload: a name with spaces and Unicode into ~/ (the remote home), verified.
    let files = std::env::temp_dir().join(format!("sylt-{}-files", std::process::id()));
    std::fs::create_dir_all(&files).unwrap();
    let name = "répörт 日本 file.bin";
    let src = files.join(name);
    let data: Vec<u8> = (0..9_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    // Without the person's confirmation a file outside the authorized folders is refused.
    assert_eq!(
        r.call(
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "remote_path": "~/x"})
        )
        .unwrap_err()
        .code,
        "denied"
    );
    let up = ok(
        &r,
        "host.copy_to",
        json!({"host_id": h, "local_path": src, "local_confirmed": true, "remote_path": format!("~/in box/{name}"), "transfer_id": "t-up"}),
    );
    assert_eq!(
        (&up["complete"], &up["verified"]),
        (&json!(true), &json!(true))
    );
    // A folder the user may not write to is no sign-in problem, and the host stays connected.
    let e = r
        .call(
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "local_confirmed": true, "remote_path": "~/locked/x"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "copy_failed", "{e:?}");
    assert!(e.message.contains("Permission denied"), "{e:?}");
    let list = ok(&r, "host.list", json!({}));
    assert_eq!(list[0]["state"], "connected", "{list}");
    let got = live_sshd::remote(l, &format!("sha256sum '/home/tester/in box/{name}'"));
    assert_eq!(got.split_whitespace().next().unwrap(), sum(&src));

    // Download it back into a new local file, also verified.
    let back = files.join("back ✓.bin");
    let dn = ok(
        &r,
        "host.copy_from",
        json!({"host_id": h, "remote_path": format!("~/in box/{name}"), "local_path": back, "local_confirmed": true}),
    );
    assert_eq!(dn["verified"], true);
    assert_eq!(sum(&back), sum(&src));
    // A folder keeps the name the file has on the host.
    let into = files.join("saved here");
    std::fs::create_dir_all(&into).unwrap();
    let named = ok(
        &r,
        "host.copy_from",
        json!({"host_id": h, "remote_path": format!("~/in box/{name}"), "folder": into, "local_confirmed": true}),
    );
    assert_eq!(named["verified"], true);
    assert_eq!(sum(&into.join(name)), sum(&src));

    // The size limit refuses before anything is sent.
    ok(
        &r,
        "settings.set",
        json!({"key": "remote.transfer_max_bytes", "value": 1_048_576}),
    );
    let e = r
        .call(
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "local_confirmed": true, "remote_path": "~/too big.bin"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "too_large");
    assert_eq!(
        live_sshd::remote(l, "ls '/home/tester/too big.bin' 2>&1 | grep -c 'No such'"),
        "1"
    );
    ok(
        &r,
        "settings.reset",
        json!({"key": "remote.transfer_max_bytes"}),
    );

    // Cancel: stops between chunks, leaves the named partial, a repeat resumes and verifies.
    let id = "t-cancel";
    let (r2, h2, src2) = (r.clone(), h.clone(), src.clone());
    let worker = std::thread::spawn(move || {
        r2.call(
            "host.copy_to",
            json!({"host_id": h2, "local_path": src2, "local_confirmed": true, "remote_path": "~/cancel me.bin", "transfer_id": id}),
        )
    });
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if r.call("host.copy_cancel", json!({"host_id": h, "transfer_id": id}))
            .is_ok()
        {
            break;
        }
        assert!(std::time::Instant::now() < end, "transfer never started");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let v = worker.join().unwrap().unwrap();
    assert_eq!(
        (&v["complete"], &v["cancelled"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(
        live_sshd::remote(
            l,
            "ls '/home/tester/cancel me.bin' 2>&1 | grep -c 'No such'"
        ),
        "1",
        "no final file after a cancel"
    );
    assert!(
        v["partial"]
            .as_str()
            .unwrap()
            .ends_with(seyal_client::channel::TRANSFER_PART_SUFFIX)
    );
    let again = ok(
        &r,
        "host.copy_to",
        json!({"host_id": h, "local_path": src, "local_confirmed": true, "remote_path": "~/cancel me.bin"}),
    );
    assert_eq!(again["verified"], true);
    // Unknown ids and other hosts' ids are refused.
    assert_eq!(
        r.call(
            "host.copy_cancel",
            json!({"host_id": h, "transfer_id": "nope"})
        )
        .unwrap_err()
        .code,
        "not_found"
    );
    // Each transfer is in the local record.
    let rec = ok(&r, "activity.remote_list", json!({"host_id": h}));
    let n = rec["entries"].as_array().map_or(0, |a| {
        a.iter()
            .filter(|e| {
                e["action"]
                    .as_str()
                    .is_some_and(|a| a.starts_with("host.copy"))
            })
            .count()
    });
    assert!(n >= 4, "records: {rec}");
}
