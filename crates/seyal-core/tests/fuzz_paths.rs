//! F17 fuzz: path confinement. Random path strings built from `..`, links (to outside and
//! inside), hard links, Unicode, over-long names, odd separators and absolute paths are offered
//! to every confined open. An open either fails with a typed error or lands on a file inside the
//! authorized root; nothing outside is read, created, truncated or listed.
//!
//! Replay and long runs: `docs/fuzzing.md`.
mod common;
mod fuzz_support;

use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, symlink},
    path::{Path, PathBuf},
};

use fuzz_support::{Rng, corpus, run};
use serde_json::json;
use seyal_core::{roots::Create, runtime::Runtime};
use std::sync::Arc;

/// Opens that succeeded, so a run shows the generator reaches both outcomes.
static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

const SECRET: &str = "OUTSIDE-SENTINEL-f17";

struct World {
    rt: Arc<Runtime>,
    root: PathBuf,
    outside: PathBuf,
    base: PathBuf,
    inodes_outside: BTreeSet<(u64, u64)>,
}

fn world() -> World {
    let base = fs::canonicalize(common::unique_dir("fuzz-paths")).unwrap();
    let (root, outside) = (base.join("root"), base.join("outside"));
    fs::create_dir_all(root.join("sub/deep")).unwrap();
    fs::create_dir_all(outside.join("dir")).unwrap();
    fs::write(outside.join("secret.txt"), SECRET).unwrap();
    fs::write(outside.join("dir/other.txt"), SECRET).unwrap();
    fs::write(root.join("sub/good.txt"), "inside").unwrap();
    fs::write(root.join("sub/deep/\u{65e5}\u{672c}.txt"), "inside").unwrap();
    symlink("../outside", root.join("link_out")).unwrap();
    symlink(outside.join("secret.txt"), root.join("sub/abs_link")).unwrap();
    symlink("../../outside/secret.txt", root.join("sub/rel_link")).unwrap();
    symlink("sub", root.join("link_in")).unwrap();
    symlink("loop_b", root.join("loop_a")).unwrap();
    symlink("loop_a", root.join("loop_b")).unwrap();
    fs::hard_link(outside.join("secret.txt"), root.join("hard")).unwrap();
    let state = base.join("state");
    fs::create_dir_all(&state).unwrap();
    let rt = Runtime::with_state(Some(state.join("layout.json")));
    rt.call("files.roots", json!({"set": [root]})).unwrap();
    let mut inodes_outside = BTreeSet::new();
    for e in walk(&outside) {
        let m = fs::metadata(&e).unwrap();
        inodes_outside.insert((m.dev(), m.ino()));
    }
    World {
        rt,
        root,
        outside,
        base,
        inodes_outside,
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        out.push(p.clone());
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            out.extend(walk(&p));
        }
    }
    out.sort();
    out
}

const PIECES: &[&str] = &[
    "..",
    ".",
    "sub",
    "deep",
    "good.txt",
    "link_out",
    "link_in",
    "abs_link",
    "rel_link",
    "hard",
    "loop_a",
    "secret.txt",
    "dir",
    "other.txt",
    "outside",
    "root",
    "",
    "\u{65e5}\u{672c}.txt",
    "e\u{301}",
    "\u{202e}txt",
    "new",
    "a b",
    "~",
    "\u{1f600}",
    "....",
    "...",
    "CON",
    "-rf",
];

fn rand_path(rng: &mut Rng, w: &World) -> String {
    // Most paths start inside the root (so the confined opens are reached); some start from a
    // known hard case: the hard link, the links out, the file inside through a link.
    let r = w.root.display();
    let mut p = match rng.below(10) {
        0 => String::new(),
        1 => "/".into(),
        2 => format!("{r}/hard"),
        3 => format!("{r}/link_in/good.txt"),
        4 => format!("{r}/sub/abs_link"),
        5 | 6 => format!("{r}/"),
        7 => format!("{r}/sub/"),
        8 => format!("{r}/link_out/"),
        _ => format!("{}/", w.base.display()),
    };
    let extra = *rng.pick(&[0usize, 0, 1, 1, 2, 4, 8]);
    for i in 0..extra {
        if i > 0 || !p.ends_with('/') {
            p.push_str(rng.pick(&["/", "/", "//", "/./"]));
        }
        match rng.below(12) {
            0 => p.push_str(&"n".repeat(*rng.pick(&[254usize, 255, 256, 300, 5000]))),
            1 => p.push_str(&rng.string_upto(&['a', 'b', '\u{0}', '\\', ':', '\n', '\u{e9}'], 6)),
            _ => p.push_str(rng.pick(PIECES)),
        }
    }
    if rng.chance(1, 6) {
        p.push('/');
    }
    p
}

fn check_path(w: &World, path: &str) {
    let canon_root = &w.root;
    // Reads.
    match w.rt.open_read(path) {
        Ok(mut f) => {
            OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let m = f.metadata().unwrap();
            assert!(
                !w.inodes_outside.contains(&(m.dev(), m.ino())),
                "{path:?} opened a file outside the root"
            );
            let mut s = String::new();
            let _ = f.read_to_string(&mut s);
            assert!(!s.contains(SECRET), "{path:?} read the outside sentinel");
        }
        Err(e) => assert!(!e.code.is_empty(), "untyped error for {path:?}"),
    }
    if let Ok(p) = w.rt.authorize_read(path) {
        let roots = w.rt.read_roots();
        assert!(
            roots.iter().any(|r| p.starts_with(r)),
            "{path:?} authorized as {p:?}"
        );
        assert!(
            !p.starts_with(&w.outside),
            "{path:?} authorized outside: {p:?}"
        );
    }
    if let Ok(d) = w.rt.open_dir_in(path, std::slice::from_ref(canon_root)) {
        let m = d.metadata().unwrap();
        assert!(
            !w.inodes_outside.contains(&(m.dev(), m.ino())),
            "{path:?} opened a directory outside the root"
        );
    }
    // Writes: whatever happens, nothing outside changes.
    let before = outside_state(w);
    for how in [Create::New, Create::Append] {
        if let Ok(mut f) = w.rt.open_write(Path::new(path), how) {
            use std::io::Write;
            let m = f.metadata().unwrap();
            assert!(
                !w.inodes_outside.contains(&(m.dev(), m.ino())),
                "{path:?} opened an outside file for writing"
            );
            let _ = f.write_all(b"fuzz");
        }
    }
    let _ = w.rt.authorize_write(Path::new(path));
    assert_eq!(
        before,
        outside_state(w),
        "{path:?} changed something outside the root"
    );
}

fn outside_state(w: &World) -> Vec<(PathBuf, u64, Vec<u8>)> {
    walk(&w.outside)
        .into_iter()
        .map(|p| {
            let len = fs::metadata(&p).map_or(0, |m| m.len());
            let body = fs::read(&p).unwrap_or_default();
            (p, len, body)
        })
        .collect()
}

#[test]
fn no_path_escapes_the_authorized_root() {
    let w = world();
    for (name, bytes) in corpus("paths") {
        let p = String::from_utf8_lossy(&bytes)
            .replace("$ROOT", &w.root.display().to_string())
            .replace("$OUT", &w.outside.display().to_string());
        check_path(&w, &p);
        eprintln!("corpus {name}: ok");
    }
    // The hard cases by name, then random ones.
    for p in [
        format!("{}/link_out/secret.txt", w.root.display()),
        format!("{}/sub/abs_link", w.root.display()),
        format!("{}/sub/rel_link", w.root.display()),
        format!("{}/hard", w.root.display()),
        format!("{}/sub/../../outside/secret.txt", w.root.display()),
        format!("{}/loop_a", w.root.display()),
        format!("{}/outside/secret.txt", w.base.display()),
        format!("{}/link_in/../link_out/dir/other.txt", w.root.display()),
    ] {
        check_path(&w, &p);
    }
    run("paths", 1_500, |c| {
        let p = rand_path(&mut c.rng, &w);
        c.record(
            p.replace(&w.root.display().to_string(), "$ROOT")
                .replace(&w.outside.display().to_string(), "$OUT")
                .as_bytes(),
        );
        check_path(&w, &p);
    });
    println!(
        "fuzz paths: {} reads were allowed, the rest refused",
        OPENED.load(std::sync::atomic::Ordering::Relaxed)
    );
}

#[test]
fn inside_paths_still_work() {
    let w = world();
    for rel in [
        "sub/good.txt",
        "link_in/good.txt",
        "sub/./deep/\u{65e5}\u{672c}.txt",
        "sub/deep/../good.txt",
    ] {
        let p = w.root.join(rel);
        let mut f =
            w.rt.open_read(&p.to_string_lossy())
                .unwrap_or_else(|e| panic!("{rel}: {e:?}"));
        let mut s = String::new();
        f.read_to_string(&mut s).unwrap();
        assert_eq!(s, "inside", "{rel}");
    }
}
