//! F13 test hygiene: scratch directories live under the run's own unique root, the helper that
//! deletes refuses anything outside it, and a finished run leaves nothing behind.
mod common;

use std::path::Path;
use std::process::Command;

#[test]
fn scratch_dirs_made_with_temp_dir_land_inside_the_private_root() {
    let t = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let root = std::fs::canonicalize(common::root()).unwrap();
    assert!(
        t.starts_with(&root),
        "{} is not inside {}",
        t.display(),
        root.display()
    );
}

#[test]
fn remove_own_removes_inside_the_root_and_never_follows_a_symlink() {
    let inside = common::unique_dir("own");
    std::fs::write(inside.join("f"), b"x").unwrap();
    common::remove_own(&inside).unwrap();
    assert!(!inside.exists());
    common::remove_own(&inside).unwrap(); // already gone: not an error

    // A link inside the root to a directory outside it: the link goes, the target stays.
    let outside = common::unique_dir("outside-target");
    std::fs::write(outside.join("keep"), b"x").unwrap();
    let link = common::unique_dir("links").join("l");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    common::remove_own(&link).unwrap();
    assert!(std::fs::symlink_metadata(&link).is_err());
    assert!(
        outside.join("keep").is_file(),
        "the link target was followed"
    );
}

fn refused(p: &Path) -> bool {
    std::panic::catch_unwind(|| {
        let _ = common::remove_own(p);
    })
    .is_err()
}

#[test]
fn remove_own_refuses_everything_outside_the_root() {
    // A sibling of the root in the shared temporary directory, made and removed by exact name.
    let root = common::root();
    let sibling = root.with_file_name(format!(
        "{}-sibling",
        root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::create_dir(&sibling).unwrap();
    std::fs::write(sibling.join("precious"), b"x").unwrap();
    let escaped = root.join("..").join(sibling.file_name().unwrap());
    let results = [
        refused(&root),
        refused(&sibling),
        refused(&escaped),
        refused(Path::new("/")),
        refused(Path::new("relative/path")),
        refused(&root.join("..")),
    ];
    let kept = sibling.join("precious").is_file();
    std::fs::remove_file(sibling.join("precious")).unwrap();
    std::fs::remove_dir(&sibling).unwrap();
    assert_eq!(
        results, [true; 6],
        "a deletion outside the root was not refused"
    );
    assert!(kept, "a refused deletion still removed the file");
    assert!(root.is_dir());
}

/// Run as a child by `a_finished_run_removes_exactly_its_own_root`; does nothing otherwise.
#[test]
fn child_makes_scratch() {
    let Some(report) = std::env::var_os("SEYAL_HYGIENE_REPORT") else {
        return;
    };
    let scratch = std::env::temp_dir().join("scratch-from-child");
    std::fs::create_dir_all(scratch.join("deep")).unwrap();
    std::fs::write(scratch.join("deep/f"), b"x").unwrap();
    std::fs::write(
        report,
        format!("{}\n{}", common::root().display(), scratch.display()),
    )
    .unwrap();
}

#[test]
fn a_finished_run_removes_exactly_its_own_root_and_nothing_next_to_it() {
    let report = common::unique_dir("report").join("paths");
    // A neighbour the child must not touch (same parent as the child's root).
    let neighbour = common::unique_dir("neighbour");
    std::fs::write(neighbour.join("f"), b"x").unwrap();
    let mut roots = vec![];
    for _ in 0..2 {
        let st = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "child_makes_scratch",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_remove("SEYAL_TEST_ROOT")
            .env("SEYAL_HYGIENE_REPORT", &report)
            .status()
            .unwrap();
        assert!(st.success());
        let text = std::fs::read_to_string(&report).unwrap();
        let mut l = text.lines();
        let (root, scratch) = (
            Path::new(l.next().unwrap()).to_owned(),
            Path::new(l.next().unwrap()).to_owned(),
        );
        assert!(
            scratch.starts_with(&root),
            "scratch {} outside root {}",
            scratch.display(),
            root.display()
        );
        assert!(!root.exists(), "the child left {} behind", root.display());
        assert!(
            root.starts_with(std::env::temp_dir()),
            "the child's root is not under the parent's temporary directory"
        );
        roots.push(root);
    }
    assert_ne!(roots[0], roots[1], "two runs shared a root name");
    assert!(
        neighbour.join("f").is_file(),
        "a neighbouring directory was touched"
    );
}

/// Run as a child by `a_hostile_test_root_variable_is_not_adopted`; does nothing otherwise.
#[test]
fn child_reports_its_environment() {
    let Some(report) = std::env::var_os("SEYAL_HYGIENE_REPORT") else {
        return;
    };
    let home = std::env::var("HOME").unwrap();
    let tmp = std::env::var("TMPDIR").unwrap();
    // The child removes something of its own inside its root through the helper.
    let victim = std::env::temp_dir().join(format!("child-scratch-{}", std::process::id()));
    std::fs::create_dir_all(&victim).unwrap();
    common::remove_own(&victim).unwrap();
    std::fs::write(
        report,
        format!("{}\n{home}\n{tmp}", common::root().display()),
    )
    .unwrap();
}

/// Runs the child with `SEYAL_TEST_ROOT=root_var` (cwd `cwd`), HOME and TMPDIR at `fake_home`, and
/// returns what it saw: (its root, HOME, TMPDIR).
fn child_with_root_var(
    root_var: &std::ffi::OsStr,
    cwd: &Path,
    fake_home: &Path,
) -> (String, String, String) {
    let report = common::unique_dir("hostile-report").join("env");
    let st = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_reports_its_environment",
            "--nocapture",
            "--test-threads=1",
        ])
        .current_dir(cwd)
        .env("SEYAL_TEST_ROOT", root_var)
        .env("HOME", fake_home)
        .env("TMPDIR", fake_home)
        .env("SEYAL_HYGIENE_REPORT", &report)
        .status()
        .unwrap();
    assert!(st.success(), "the child did not run to the end");
    let text = std::fs::read_to_string(&report).unwrap();
    let mut l = text.lines();
    (
        l.next().unwrap().into(),
        l.next().unwrap().into(),
        l.next().unwrap().into(),
    )
}

#[test]
fn a_forged_marker_relative_or_symlinked_root_is_not_adopted_and_the_environment_is_isolated() {
    // A directory that looks like a root (forged marker) but is the user's "home" here.
    let fake_home = common::unique_dir("forged-home");
    std::fs::create_dir_all(fake_home.join("victim")).unwrap();
    std::fs::write(fake_home.join("victim/precious"), b"x").unwrap();
    std::fs::write(fake_home.join(".seyal-test-root"), b"").unwrap();
    let link = common::unique_dir("links").join("root-link");
    std::os::unix::fs::symlink(&fake_home, &link).unwrap();
    let parent = fake_home.parent().unwrap();
    let relative = fake_home.file_name().unwrap().to_owned();
    let cases: [(&std::ffi::OsStr, &Path, &str); 3] = [
        (
            fake_home.as_os_str(),
            &fake_home,
            "a forged marker with HOME at the same directory",
        ),
        (
            relative.as_os_str(),
            parent,
            "a relative path found from the working directory",
        ),
        (
            link.as_os_str(),
            &fake_home,
            "a symlink to a directory with a forged marker",
        ),
    ];
    for (var, cwd, what) in cases {
        let (root, home, tmp) = child_with_root_var(var, cwd, &fake_home);
        // The forged directory may be adopted only if it is exactly the supplied absolute, real
        // directory; then the environment must still point inside it, never at the old values.
        let adopted = Path::new(&root) == fake_home;
        if adopted {
            assert!(
                home == fake_home.join("h").display().to_string(),
                "{what}: HOME not isolated: {home}"
            );
            assert!(
                tmp == fake_home.display().to_string(),
                "{what}: TMPDIR {tmp}"
            );
        } else {
            assert!(
                home.starts_with(&root) && tmp.starts_with(&root),
                "{what}: not isolated: {home} {tmp}"
            );
            assert!(
                !Path::new(&root).exists(),
                "{what}: the child's own root was left behind"
            );
        }
        assert!(
            fake_home.join("victim/precious").is_file(),
            "{what}: the child touched the directory the variable named"
        );
        assert!(
            !home.is_empty() && home != fake_home.display().to_string(),
            "{what}: HOME stayed {home}"
        );
    }
}

#[test]
fn a_hostile_test_root_variable_is_not_adopted() {
    // A throwaway "home": a directory with a file the child must never touch, exported as
    // SEYAL_TEST_ROOT (and as HOME and TMPDIR) the way a careless shell might.
    let fake_home = common::unique_dir("fake-home");
    std::fs::create_dir_all(fake_home.join("victim")).unwrap();
    std::fs::write(fake_home.join("victim/precious"), b"x").unwrap();
    assert!(!fake_home.join(".seyal-test-root").exists());
    let report = common::unique_dir("hostile-report").join("env");
    let st = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_reports_its_environment",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SEYAL_TEST_ROOT", &fake_home)
        .env("HOME", &fake_home)
        .env("TMPDIR", &fake_home)
        .env("SEYAL_HYGIENE_REPORT", &report)
        .status()
        .unwrap();
    assert!(st.success(), "the child did not run to the end");
    let text = std::fs::read_to_string(&report).unwrap();
    let mut l = text.lines();
    let (root, home, tmp) = (l.next().unwrap(), l.next().unwrap(), l.next().unwrap());
    assert_ne!(
        Path::new(root),
        fake_home,
        "the hostile directory was adopted as the root"
    );
    assert!(
        home.starts_with(root) && tmp.starts_with(root),
        "HOME/TMPDIR were not isolated: {home} {tmp}"
    );
    assert!(
        fake_home.join("victim/precious").is_file(),
        "something inside the hostile directory was touched"
    );
    assert!(
        !Path::new(root).exists(),
        "the child's own root was not removed"
    );
}

#[test]
fn remove_own_and_root_refuse_a_directory_without_the_marker() {
    let fake = common::unique_dir("no-marker");
    let marker = fake.join(".seyal-test-root");
    assert!(!marker.exists());
    let st = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_asks_root",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SEYAL_HYGIENE_FAKE", &fake)
        .status()
        .unwrap();
    assert!(st.success());
}

/// Run as a child: with the root variable pointing at a directory without the marker, `root()`
/// panics (the constructor did not adopt it, so it made its own and overwrote the variable; the
/// assertion below pins the helper itself).
#[test]
fn child_asks_root() {
    let Some(fake) = std::env::var_os("SEYAL_HYGIENE_FAKE") else {
        return;
    };
    // SAFETY: the test harness runs this single test on one thread (`--test-threads=1`).
    unsafe { std::env::set_var("SEYAL_TEST_ROOT", &fake) };
    let refused = std::panic::catch_unwind(common::root).is_err();
    assert!(refused, "root() accepted a directory without the marker");
    let removal = std::panic::catch_unwind(|| common::remove_own(Path::new(&fake).join("x")));
    assert!(
        removal.is_err(),
        "remove_own acted under a directory without the marker"
    );
}
