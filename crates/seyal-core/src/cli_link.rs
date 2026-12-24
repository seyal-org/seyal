//! A stable name for the command-line client inside panes.
//!
//! The client's own path can change (an app moved, updated or translocated). Panes get a link in
//! the state directory that always points at the current one, and that directory on `PATH`, so a
//! tool in a pane can call `seyalctl` or `$SEYAL_CLI` without knowing where the app lives.
//!
//! Only the runtime that owns the state directory calls this, and a state directory has one live
//! owner at a time (`statelock`), so two running builds never rewrite the same link; builds with
//! their own state directories each have their own.

use std::path::{Path, PathBuf};

/// `(the path to hand out as SEYAL_CLI, the directory to put on PATH)`. Falls back to `cli`
/// itself with no directory when no link can be kept (no state directory, a refused write).
pub(crate) fn stable(state_dir: Option<&Path>, cli: &str) -> (String, Option<PathBuf>) {
    let Some(dir) = state_dir.map(|d| d.join("bin")) else {
        return (cli.to_string(), None);
    };
    match link(&dir, Path::new(cli)) {
        Some(l) => (l.display().to_string(), Some(dir)),
        None => (cli.to_string(), None),
    }
}

fn link(dir: &Path, target: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .ok()?;
    let name = dir.join("seyalctl");
    if std::fs::read_link(&name).is_ok_and(|t| t == target) {
        return Some(name);
    }
    // Replace atomically: a pane starting at the same moment sees the old link or the new one.
    let tmp = dir.join(format!(".seyalctl.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    symlink(target, &tmp).ok()?;
    if std::fs::rename(&tmp, &name).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_follows_the_client_and_is_kept_when_it_already_points_there() {
        let root = std::env::temp_dir().join(format!("seyal-cli-link-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (a, b) = (root.join("a-ctl"), root.join("b-ctl"));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let (got, bin) = stable(Some(&root), a.to_str().unwrap());
        assert_eq!(bin, Some(root.join("bin")));
        assert_eq!(std::fs::read_link(&got).unwrap(), a);
        let (again, _) = stable(Some(&root), a.to_str().unwrap());
        assert_eq!(got, again);
        stable(Some(&root), b.to_str().unwrap());
        assert_eq!(std::fs::read_link(&got).unwrap(), b);
        assert_eq!(
            stable(None, "/x/seyalctl"),
            ("/x/seyalctl".to_string(), None)
        );
        let _ = crate::test_support::remove_own(&root);
    }
}
