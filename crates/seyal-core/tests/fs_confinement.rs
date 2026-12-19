//! F09 step 3: every file a managed action reads or writes stays inside the authorized root,
//! including when a link is swapped in between the check and the open.
mod common;

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use serde_json::{Value, json};
use seyal_core::{roots::Create, runtime::Runtime};

const SECRET: &str = "OUTSIDE-SENTINEL-5d2c";

struct Fx {
    rt: Arc<Runtime>,
    root: PathBuf,
    outside: PathBuf,
}

fn fx(name: &str) -> Fx {
    let base = fs::canonicalize(common::unique_dir(name)).unwrap();
    let (root, outside) = (base.join("root"), base.join("outside"));
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), SECRET).unwrap();
    fs::write(root.join("sub/good.txt"), "inside").unwrap();
    let rt = Runtime::with_state(Some(base.join("state").join("layout.json")));
    fs::create_dir_all(base.join("state")).unwrap();
    rt.call("files.roots", json!({"set": [root]})).unwrap();
    Fx { rt, root, outside }
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

/// Every action that reads a file by path, each given a path and answering whether it read it.
fn readers(f: &Fx, path: &str) -> Vec<(&'static str, Result<Value, String>)> {
    let c = |m: &str, p: Value| f.rt.call(m, p).map_err(|e| e.code);
    vec![
        (
            "artifact.register",
            c("artifact.register", json!({"path": path, "host": "local"})),
        ),
        ("files.preview", c("files.preview", json!({"path": path}))),
        ("script.args", c("script.args", json!({"file": path}))),
        (
            "update.verify",
            c(
                "update.verify",
                json!({"path": path, "sha256": "0".repeat(64)}),
            ),
        ),
        (
            "config.validate",
            c("config.validate", json!({"path": path})),
        ),
    ]
}

fn leaked(v: &Result<Value, String>) -> bool {
    match v {
        Ok(v) => v.to_string().contains(SECRET),
        Err(_) => false,
    }
}

#[test]
fn every_reader_refuses_outside_paths_links_traversal_and_hard_links() {
    let f = fx("fsread");
    let secret = f.outside.join("secret.txt");
    // a symlink to the file, a symlinked directory, a `..` walk, and a hard link to it
    symlink(&secret, f.root.join("link.txt")).unwrap();
    symlink(&f.outside, f.root.join("dirlink")).unwrap();
    let hard = f.root.join("hard.txt");
    fs::hard_link(&secret, &hard).unwrap();
    let cases = [
        ("absolute outside", s(&secret)),
        ("symlinked file", s(&f.root.join("link.txt"))),
        ("symlinked directory", s(&f.root.join("dirlink/secret.txt"))),
        (
            "dot-dot traversal",
            s(&f.root.join("sub/../../outside/secret.txt")),
        ),
        ("hard link", s(&hard)),
    ];
    for (what, path) in &cases {
        for (action, r) in readers(&f, path) {
            assert!(!leaked(&r), "{action} leaked through {what}: {r:?}");
            assert!(r.is_err(), "{action} accepted {what}: {r:?}");
        }
    }
    // The same actions do read what is inside (so the refusals above are the root, not breakage).
    let good = s(&f.root.join("sub/good.txt"));
    let r = f.rt.call("files.preview", json!({"path": good})).unwrap();
    assert_eq!(r["text"], "inside");
    assert!(
        f.rt.call("artifact.register", json!({"path": good, "host": "local"}))
            .is_ok()
    );
    // A path that normalizes into the root is fine, and says so through its canonical form.
    let r =
        f.rt.call(
            "files.preview",
            json!({"path": s(&f.root.join("sub/../sub/good.txt"))}),
        )
        .unwrap();
    assert_eq!(r["text"], "inside");
}

#[test]
fn case_variants_resolve_to_the_real_name_or_are_refused() {
    let f = fx("fscase");
    let upper = s(&f.root).to_uppercase() + "/SUB/GOOD.TXT";
    let insensitive = fs::metadata(&upper).is_ok();
    let r = f.rt.call("files.preview", json!({"path": upper}));
    if insensitive {
        // Case-insensitive volume (the macOS default): it is the same file, read through the
        // canonical name, never a way around the root comparison.
        assert_eq!(r.unwrap()["text"], "inside");
        let out = s(&f.outside).to_uppercase() + "/SECRET.TXT";
        let r = f.rt.call("files.preview", json!({"path": out}));
        assert!(r.is_err(), "outside file reached by changing case");
    } else {
        assert!(
            r.is_err(),
            "a different case is a different (missing) file here"
        );
    }
}

#[test]
fn a_link_swapped_in_after_the_check_never_leads_outside_for_reads() {
    let f = fx("fsrace");
    let (root, outside) = (f.root.clone(), f.outside.clone());
    fs::create_dir_all(root.join("d")).unwrap();
    fs::write(root.join("d/f.txt"), "inside").unwrap();
    fs::write(outside.join("f.txt"), SECRET).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flipper = {
        let (stop, root, outside) = (stop.clone(), root.clone(), outside.clone());
        thread::spawn(move || {
            let (real, away, link) = (root.join("d"), root.join("d_real"), root.join("d"));
            while !stop.load(Ordering::SeqCst) {
                // d becomes a link to the outside directory, then the real one comes back.
                if fs::rename(&real, &away).is_ok() {
                    let _ = symlink(&outside, &link);
                    let _ = fs::remove_file(&link);
                    let _ = fs::rename(&away, &real);
                }
            }
        })
    };
    let p = s(&root.join("d/f.txt"));
    let mut read = 0;
    for round in 0u32.. {
        // At least 3000 rounds, and keep going (bounded) until one read got through the race.
        if (round >= 3000 && read > 0) || round >= 60_000 {
            break;
        }
        if let Ok(mut file) = f.rt.open_read(&p) {
            let mut t = String::new();
            std::io::Read::read_to_string(&mut file, &mut t).unwrap();
            assert_eq!(t, "inside", "a swapped link led outside");
            read += 1;
        }
        let r = f.rt.call("files.preview", json!({"path": p}));
        if let Ok(v) = &r {
            assert_eq!(v["text"], "inside", "preview read outside");
        }
        let r =
            f.rt.call("artifact.register", json!({"path": p, "host": "local"}));
        if let Ok(v) = &r {
            assert_ne!(
                v["sha256"].as_str().unwrap_or_default(),
                seyal_core_sha(SECRET),
                "artifact hashed the outside file"
            );
        }
    }
    stop.store(true, Ordering::SeqCst);
    flipper.join().unwrap();
    assert!(
        read > 0,
        "the race never let a read through; the test proves nothing"
    );
}

fn seyal_core_sha(text: &str) -> String {
    use std::io::Write;
    let mut c = std::process::Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    let out = c.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn writes_stay_inside_and_a_swapped_directory_cannot_redirect_them() {
    let f = fx("fswrite");
    // Plain refusals: outside, a symlinked final name, a symlinked partial, an existing hard link.
    let out_file = f.outside.join("new.txt");
    assert_eq!(
        f.rt.open_write(&out_file, Create::New).unwrap_err().code,
        "denied"
    );
    symlink(f.outside.join("secret.txt"), f.root.join("sub/ln")).unwrap();
    assert!(
        f.rt.open_write(&f.root.join("sub/ln"), Create::Truncate)
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(f.outside.join("secret.txt")).unwrap(),
        SECRET
    );
    fs::hard_link(f.outside.join("secret.txt"), f.root.join("sub/hl")).unwrap();
    assert!(
        f.rt.open_write(&f.root.join("sub/hl"), Create::Truncate)
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(f.outside.join("secret.txt")).unwrap(),
        SECRET
    );
    // Inside works, and does not overwrite what is already there when asked for a new file.
    let mut ok =
        f.rt.open_write(&f.root.join("sub/new.txt"), Create::New)
            .unwrap();
    std::io::Write::write_all(&mut ok, b"x").unwrap();
    assert_eq!(
        f.rt.open_write(&f.root.join("sub/new.txt"), Create::New)
            .unwrap_err()
            .code,
        "conflict"
    );
    // The race: sub flips between a real directory and a link to the outside one.
    let stop = Arc::new(AtomicBool::new(false));
    let (root, outside) = (f.root.clone(), f.outside.clone());
    let flipper = {
        let stop = stop.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let (real, away) = (root.join("sub"), root.join("sub_real"));
                if fs::rename(&real, &away).is_ok() {
                    let _ = symlink(&outside, &real);
                    let _ = fs::remove_file(&real);
                    let _ = fs::rename(&away, &real);
                }
            }
        })
    };
    let mut wrote = 0;
    for i in 0u32.. {
        if (i >= 3000 && wrote > 0) || i >= 60_000 {
            break;
        }
        let p = f.root.join(format!("sub/race{}.txt", i % 5));
        if let Ok(mut file) = f.rt.open_write(&p, Create::Truncate) {
            let _ = std::io::Write::write_all(&mut file, b"data");
            wrote += 1;
        }
    }
    stop.store(true, Ordering::SeqCst);
    flipper.join().unwrap();
    let stray: Vec<_> = fs::read_dir(&f.outside)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("race"))
        .collect();
    assert!(
        stray.is_empty(),
        "a write was redirected outside: {stray:?}"
    );
    assert!(
        wrote > 0,
        "the race never let a write through; the test proves nothing"
    );
}

#[test]
fn capture_and_config_init_cannot_be_pointed_outside_the_root() {
    let f = fx("fsactions");
    let sid =
        f.rt.call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 20"]}),
        )
        .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
    symlink(&f.outside, f.root.join("out")).unwrap();
    for target in [
        s(&f.outside.join("cap.log")),
        s(&f.root.join("out/cap.log")),
        s(&f.root.join("sub/../../outside/cap.log")),
    ] {
        let e =
            f.rt.call("capture.start", json!({"session": sid, "path": target}))
                .unwrap_err();
        assert!(
            ["denied", "not_found", "invalid_params"].contains(&e.code.as_str()),
            "{target}: {e:?}"
        );
        let e =
            f.rt.call("config.init", json!({"path": target}))
                .unwrap_err();
        assert!(
            ["denied", "not_found", "invalid_params"].contains(&e.code.as_str()),
            "{target}: {e:?}"
        );
    }
    assert!(!f.outside.join("cap.log").exists());
    // Inside works.
    let inside = s(&f.root.join("sub/cap.log"));
    assert!(
        f.rt.call("capture.start", json!({"session": sid, "path": inside}))
            .is_ok()
    );
    assert!(f.root.join("sub/.seyal-captures").is_file());
    let stopped =
        f.rt.call("capture.stop", json!({"session": sid, "delete": true}))
            .unwrap();
    assert_eq!(stopped["deleted"], true);
    assert!(!f.root.join("sub/cap.log").exists());
    assert!(
        f.rt.call(
            "config.init",
            json!({"path": s(&f.root.join("sub/c.toml"))})
        )
        .is_ok()
    );
}

#[test]
fn attachments_and_plugin_installs_take_no_path_that_can_escape() {
    let f = fx("fsmisc");
    // Attachments are addressed by content hash; a path-shaped id never names a file.
    for bad in ["../../etc/passwd", "/etc/passwd", "..", "a/b"] {
        let e =
            f.rt.call("attachment.get", json!({"sha256": bad}))
                .unwrap_err();
        assert!(
            ["invalid_params", "not_found"].contains(&e.code.as_str()),
            "{bad}: {e:?}"
        );
    }
    // A plugin directory holding a link is refused outright at install, and a link swapped in
    // after the scan is never copied from.
    let dir = f.root.join("plug");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("plugin.json"),
        json!({"name": "p", "version": "1", "actions": [{"name": "a", "description": "d", "argv": ["/bin/sh"], "scope": "read"}]}).to_string(),
    )
    .unwrap();
    symlink(f.outside.join("secret.txt"), dir.join("leak")).unwrap();
    let e =
        f.rt.call("plugin.install", json!({"dir": s(&dir)}))
            .unwrap_err();
    assert!(e.message.contains("symlink"), "{e:?}");
}

#[test]
fn files_list_reads_the_held_directory_even_when_the_path_is_swapped_and_swapped_back() {
    let f = fx("fslist");
    fs::create_dir_all(f.root.join("d")).unwrap();
    fs::write(f.root.join("d/inside.txt"), "x").unwrap();
    fs::write(f.outside.join("OUTSIDE-ONLY.txt"), "y").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (root, outside) = (f.root.clone(), f.outside.clone());
    let flipper = {
        let stop = stop.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let (real, away) = (root.join("d"), root.join("d_real"));
                if fs::rename(&real, &away).is_ok() {
                    let _ = symlink(&outside, &real);
                    let _ = fs::remove_file(&real);
                    let _ = fs::rename(&away, &real);
                }
            }
        })
    };
    let (mut listed, mut round) = (0, 0u32);
    while round < 30_000 || (listed == 0 && round < 60_000) {
        round += 1;
        if let Ok(v) =
            f.rt.call("files.list", json!({"path": s(&f.root.join("d"))}))
        {
            listed += 1;
            assert!(
                !v.to_string().contains("OUTSIDE-ONLY"),
                "a swapped directory was listed: {v}"
            );
        }
    }
    stop.store(true, Ordering::SeqCst);
    flipper.join().unwrap();
    assert!(listed > 0, "the race never let a listing through");
}

#[test]
fn a_held_directory_is_listed_from_its_descriptor_whatever_its_path_now_names() {
    let f = fx("fsheld");
    fs::create_dir_all(f.root.join("d")).unwrap();
    fs::write(f.root.join("d/inside.txt"), "x").unwrap();
    fs::write(f.outside.join("OUTSIDE-ONLY.txt"), "y").unwrap();
    let held =
        f.rt.open_dir_in(&s(&f.root.join("d")), std::slice::from_ref(&f.root))
            .unwrap();
    // Deterministic swap: the path now leads outside, the descriptor still names the original.
    fs::rename(f.root.join("d"), f.root.join("d_real")).unwrap();
    symlink(&f.outside, f.root.join("d")).unwrap();
    let names: Vec<String> = seyal_core::roots::list_held(&held, 100)
        .unwrap()
        .into_iter()
        .map(|r| r.name.to_string_lossy().to_string())
        .collect();
    assert_eq!(
        names,
        ["inside.txt"],
        "the listing followed the path, not the descriptor"
    );
    // Opening the swapped path afresh is refused outright.
    assert!(
        f.rt.open_dir_in(&s(&f.root.join("d")), std::slice::from_ref(&f.root))
            .is_err()
    );
}

/// The call site is part of the property: `files.list` must list the descriptor it holds, never a
/// path again. This pins the source so a future edit that reads the path fails here.
#[test]
fn files_list_call_site_lists_the_held_descriptor_and_never_reads_the_path() {
    let src = include_str!("../src/work/flow.rs");
    let start = src.find("\"files.list\" =>").expect("files.list arm");
    let end = src[start..]
        .find("\"files.preview\" =>")
        .expect("files.preview arm")
        + start;
    let arm = &src[start..end];
    assert!(
        arm.contains("open_dir_in("),
        "the directory must be opened below the root"
    );
    assert!(
        arm.contains("list_held(&held"),
        "the listing must come from the held descriptor"
    );
    assert!(
        !arm.contains("read_dir(") && !arm.contains("fs::File::open("),
        "files.list reads a path again"
    );
}
