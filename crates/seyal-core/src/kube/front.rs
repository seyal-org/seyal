//! The front kubeconfig of a `kube.open_pane` pane: a 0600 file in `<state>/kube/` that the
//! pane's KUBECONFIG lists first. It holds `current-context` and one context entry naming the
//! user's own cluster and user plus the pane's namespace (the chosen one, else the context's
//! own). The entry is there even when no namespace was chosen, so that kubectl writes a later
//! `set-context --current` into this file and not into the user's own. No
//! server, certificate, token or auth-plugin setting is ever written: those stay in the user's
//! files, listed after it.
//!
//! Lifetime: removed when the pane's session ends (`Runtime::end_session`). A file left by a
//! daemon that stopped without ending its sessions is removed by the next `kube.open_pane`, which
//! keeps only the files of sessions this daemon still runs. That is safe because no other
//! process can be using one: a cold restart starts new shells without it, and a live handoff is
//! refused while a pane started this way is live (the successor would not know the file).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde_json::json;

use super::Context;

/// File names Seyal writes here: `pane-<random>.json`.
const PREFIX: &str = "pane-";
const SUFFIX: &str = ".json";

/// Serializes `kube.open_pane`: a sweep never sees a file whose session is still starting.
pub(super) fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// The file's content: names only.
pub(super) fn content(ctx: &Context, namespace: Option<&str>) -> serde_json::Value {
    let mut v = json!({"apiVersion": "v1", "kind": "Config", "current-context": ctx.name});
    if let (Some(cluster), Some(user)) = (&ctx.cluster, &ctx.user) {
        let mut entry = json!({"cluster": cluster, "user": user});
        if let Some(ns) = namespace.or(ctx.namespace.as_deref()) {
            entry["namespace"] = json!(ns);
        }
        v["contexts"] = json!([{"name": ctx.name, "context": entry}]);
    }
    v
}

/// Writes a new front file in `dir` (created 0700) and returns its path and what was written.
pub(super) fn write(
    dir: &Path,
    ctx: &Context,
    namespace: Option<&str>,
) -> std::io::Result<(PathBuf, Vec<u8>)> {
    crate::private::create_dir(dir)?;
    crate::private::tighten_dir(dir)?;
    let path = dir.join(format!(
        "{PREFIX}{}{SUFFIX}",
        crate::private::random_hex(12)?
    ));
    let bytes =
        serde_json::to_vec_pretty(&content(ctx, namespace)).map_err(std::io::Error::other)?;
    crate::private::write(&path, &bytes)?;
    Ok((path, bytes))
}

/// Whether the file still holds exactly `written`. kubectl writes a changed current context or
/// namespace (`kubectl config use-context`, `set-context --current`) into the first KUBECONFIG
/// file that has the context, which is this one: after that the launch record no longer says
/// where the pane is.
pub(super) fn intact(path: &Path, written: &[u8]) -> bool {
    crate::private::read_bounded(path, written.len() as u64 + 1).is_ok_and(|now| now == written)
}

/// Removes one front file; one already gone is fine.
pub(super) fn remove(path: &Path) {
    if is_front(path) {
        let _ = std::fs::remove_file(path);
    }
}

fn is_front(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(SUFFIX))
}

/// Removes every front file in `dir` that is not in `keep`. Other files are left alone.
pub(super) fn sweep(dir: &Path, keep: &HashSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_front(&path) && !keep.contains(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Context {
        Context {
            name: "dev".into(),
            cluster: Some("c-dev".into()),
            user: Some("u-dev".into()),
            namespace: Some("team-a".into()),
            unusable: None,
        }
    }

    #[test]
    fn content_selects_the_context_and_names_only() {
        assert_eq!(
            content(&ctx(), None),
            json!({"apiVersion": "v1", "kind": "Config", "current-context": "dev",
                "contexts": [{"name": "dev", "context":
                    {"cluster": "c-dev", "user": "u-dev", "namespace": "team-a"}}]})
        );
        let bare = Context {
            namespace: None,
            ..ctx()
        };
        assert_eq!(
            content(&bare, None)["contexts"][0]["context"],
            json!({"cluster": "c-dev", "user": "u-dev"})
        );
        let nameless = Context {
            cluster: None,
            ..ctx()
        };
        assert_eq!(content(&nameless, Some("x")).get("contexts"), None);
        assert_eq!(
            content(&ctx(), Some("other"))["contexts"],
            json!([{"name": "dev", "context": {"cluster": "c-dev", "user": "u-dev", "namespace": "other"}}])
        );
    }

    #[test]
    fn written_private_and_swept_unless_kept() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::test_support::unique_dir("kube-front");
        let dir = base.join("kube");
        let (a, wrote) = write(&dir, &ctx(), None).unwrap();
        let (b, _) = write(&dir, &ctx(), Some("x")).unwrap();
        assert!(intact(&a, &wrote));
        std::fs::write(&a, r#"{"current-context":"prod"}"#).unwrap();
        assert!(!intact(&a, &wrote), "a changed file is noticed");
        assert!(
            !intact(&dir.join("pane-gone.json"), &wrote),
            "so is a missing one"
        );
        let other = dir.join("keep-me.txt");
        std::fs::write(&other, "x").unwrap();
        assert_eq!(
            std::fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        sweep(&dir, &HashSet::from([b.clone()]));
        assert!(!a.exists() && b.exists() && other.exists());
        remove(&other);
        assert!(other.exists(), "only front files are removed");
        remove(&b);
        assert!(!b.exists());
        let _ = crate::test_support::remove_own(&base);
    }
}
