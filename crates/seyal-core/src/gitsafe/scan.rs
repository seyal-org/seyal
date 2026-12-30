//! What the config scan looks at beyond the repository's own config: the submodules git would
//! start a child in, and whether a listing's keys can be judged at all. Anything git would read
//! is either scanned here or makes the read refused (`None`); only what git itself would not
//! read is passed over.

use std::{
    ffi::OsStr,
    io::{ErrorKind, Read},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    time::Instant,
};

use super::{
    plain, risky_key,
    runner::{Run, before_deadline, run_bounded_filtered_until},
};

/// Most directories looked at, and most configs kept, below `<common>/modules`.
const MODULE_VISITS: usize = 8192;
pub(super) const MODULE_CONFIGS: usize = 1024;

/// Most submodules followed, in total and in depth.
const MAX_SUBMODULES: usize = 256;
const MAX_SUBMODULE_DEPTH: u8 = 4;

/// Longest `.git` pointer file read.
const MAX_GITFILE: u64 = 8192;

/// Nothing is there (so git reads nothing either).
fn absent(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Config files of absorbed submodules (`<common>/modules/**/config`): git spawns `status` and
/// `diff` inside a submodule, and that child reads the submodule's own config. `None` when there
/// are more than the limits allow, or a directory cannot be listed: the read is refused rather
/// than partly scanned.
pub(super) fn module_configs(common: &Path, deadline: Option<Instant>) -> Option<Vec<PathBuf>> {
    let mut out = vec![];
    let mut visits = 0usize;
    let mut todo = vec![(common.join("modules"), 0u8)];
    while let Some((d, depth)) = todo.pop() {
        if !before_deadline(deadline) {
            return None;
        }
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(e) if absent(&e) => continue,
            // Unlistable is not empty: git can still open a config below by its path.
            Err(_) => return None,
        };
        for e in rd {
            let e = e.ok()?;
            let kind = e.file_type().ok()?;
            let p = e.path();
            // Only directories (and links to them) count: a flood of plain files cannot use
            // the budget up.
            let linked = kind.is_symlink() && std::fs::metadata(&p).is_ok_and(|m| m.is_dir());
            if !kind.is_dir() && !linked {
                continue;
            }
            visits += 1;
            if visits > MODULE_VISITS {
                return None;
            }
            // A directory called `config` (a branch `config/x` under `refs`) is not a config.
            if std::fs::metadata(p.join("config")).is_ok_and(|m| !m.is_dir()) {
                if out.len() >= MODULE_CONFIGS {
                    return None;
                }
                out.push(p.join("config"));
                // With `extensions.worktreeConfig` a git directory also reads this one.
                out.push(p.join("config.worktree"));
            }
            if depth < 8 {
                todo.push((p.join("modules"), depth + 1));
                // A linked directory is not walked into beyond its own `modules`.
                if !linked {
                    todo.push((p, depth + 1));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    Some(out)
}

/// Where a submodule's git directory is, from the `.git` in its work tree, read as git reads it:
/// a directory (an embedded repository) or a file `gitdir: <path>` (a repository kept
/// elsewhere), either of them possibly behind links. `Some(None)`: there is no `.git`, so git
/// does not enter. `None`: there is one that cannot be read that way, and the read is refused.
fn submodule_gitdir(sub_top: &Path) -> Option<Option<PathBuf>> {
    let dot = sub_top.join(".git");
    // `metadata` follows a link: a `.git` that is a link to a directory is that directory.
    let m = match std::fs::metadata(&dot) {
        Ok(m) => m,
        Err(e) if absent(&e) => return Some(None),
        Err(_) => return None,
    };
    if m.is_dir() {
        return Some(Some(dot));
    }
    if !m.is_file() {
        return None;
    }
    // A link is followed (git does), but only a regular file is read, bounded and without
    // blocking, whatever the name was replaced with in between.
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&dot)
        .ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut b = vec![];
    f.take(MAX_GITFILE + 1).read_to_end(&mut b).ok()?;
    if b.len() as u64 > MAX_GITFILE {
        return None;
    }
    // git's parsing: the exact prefix, and only trailing line ends are dropped (spaces and inner
    // newlines are part of the path).
    let mut p = b.strip_prefix(b"gitdir: ")?;
    while let Some(rest) = p.strip_suffix(b"\n").or_else(|| p.strip_suffix(b"\r")) {
        p = rest;
    }
    if p.is_empty() || p.contains(&0) {
        return None;
    }
    let p = PathBuf::from(OsStr::from_bytes(p));
    Some(Some(if p.is_absolute() { p } else { sub_top.join(p) }))
}

/// The git directories of every submodule below `top` that has been set up, however it is kept
/// (absorbed, embedded, behind a `.git` file or link, in a linked worktree), found through the
/// gitlinks in the index, and the `.git` entries to watch (one that appears later changes the
/// answer). `None` on a timeout, a `.git` that cannot be read, or more submodules than the
/// limits allow: the read is refused.
pub(super) fn submodule_gitdirs(
    top: &Path,
    depth: u8,
    dirs: &mut Vec<PathBuf>,
    watch: &mut Vec<PathBuf>,
    deadline: Option<Instant>,
) -> Option<()> {
    if !before_deadline(deadline) {
        return None;
    }
    let mut c = plain(top);
    c.args(["ls-files", "--stage", "-z", "--full-name"]);
    // Only the gitlinks are kept, however long the listing is; a failure refuses the read.
    let bytes = match run_bounded_filtered_until(c, Some(|r| r.starts_with(b"160000 ")), deadline) {
        Run::Ok(b) => b,
        Run::Failed | Run::TimedOut => return None,
    };
    // Paths are bytes: a name that is not UTF-8 is as real to git as any other.
    for rec in bytes.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        if !before_deadline(deadline) {
            return None;
        }
        let tab = rec.iter().position(|&b| b == b'\t')?;
        let sub_top = top.join(OsStr::from_bytes(&rec[tab + 1..]));
        watch.push(sub_top.join(".git"));
        let Some(g) = submodule_gitdir(&sub_top)? else {
            continue; // not set up: nothing for git to read
        };
        if dirs.len() >= MAX_SUBMODULES {
            return None;
        }
        if !dirs.contains(&g) {
            dirs.push(g);
        }
        if depth >= MAX_SUBMODULE_DEPTH {
            // Deeper than the scan goes: refused, not skipped.
            return None;
        }
        submodule_gitdirs(&sub_top, depth + 1, dirs, watch, deadline)?;
    }
    Some(())
}

/// Whether a key that is not UTF-8 (only its subsection can be) names no program and no file to
/// include. Judged on the ASCII section and last component, as any other key is.
fn harmless_non_utf8_key(key: &[u8]) -> bool {
    let (Some(first), Some(last)) = (
        key.iter().position(|&b| b == b'.'),
        key.iter().rposition(|&b| b == b'.'),
    ) else {
        return false;
    };
    let ascii = |b: &[u8]| {
        std::str::from_utf8(b)
            .ok()
            .filter(|s| s.is_ascii())
            .map(str::to_ascii_lowercase)
    };
    let (Some(section), Some(name)) = (ascii(&key[..first]), ascii(&key[last + 1..])) else {
        return false;
    };
    match section.as_str() {
        "remote" => matches!(
            name.as_str(),
            "url"
                | "pushurl"
                | "fetch"
                | "push"
                | "tagopt"
                | "prune"
                | "prunetags"
                | "mirror"
                | "skipdefaultupdate"
                | "skipfetchall"
                | "followremotehead"
                | "gh-resolved"
        ),
        "submodule" => matches!(
            name.as_str(),
            "url" | "active" | "branch" | "ignore" | "fetchrecursesubmodules"
        ),
        // Every name in these can lead to a program, a file or another transport.
        "credential" | "filter" | "gpg" | "hook" | "http" | "includeif" | "lfs" | "merge"
        | "pager" => false,
        _ => !risky_key(&format!("{section}.x.{name}")),
    }
}

/// Whether every repository-local entry of a `--list -z` listing can be judged, or the read must
/// be refused.
///
/// A config section's subsection name can be any bytes (`[filter "\xff"]`). The listing is
/// decoded lossily, so such a name becomes `filter.<U+FFFD>.clean`; an override would then be
/// set for that mangled key while the repository's real one stayed live. A key that is not UTF-8
/// cannot be written faithfully into a `GIT_CONFIG_KEY_n` override either, so it is refused
/// unless it is one that never needs one. An include whose path is not UTF-8 is refused too: the
/// file it names could not be found again. Other values may hold any bytes.
pub(super) fn config_scannable(bytes: &[u8], with_scope: bool) -> bool {
    let stride = if with_scope { 3 } else { 2 };
    let fields: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut i = 0;
    while i + stride <= fields.len() {
        // Only the local and worktree scopes are neutralised by `parse_config`, so only those
        // gate the refusal: an odd key in the user's own global config must not refuse every
        // repository they inspect.
        let in_scope = !with_scope || matches!(fields[i], b"local" | b"worktree");
        if in_scope {
            let rec = fields[i + stride - 1];
            let (key, value) = rec
                .iter()
                .position(|&b| b == b'\n')
                .map_or((rec, &rec[..0]), |n| (&rec[..n], &rec[n + 1..]));
            match std::str::from_utf8(key) {
                Err(_) if !harmless_non_utf8_key(key) => return false,
                Err(_) => {}
                Ok(k) => {
                    let k = k.to_ascii_lowercase();
                    let include = k == "include.path"
                        || (k.starts_with("includeif.") && k.ends_with(".path"));
                    if include && std::str::from_utf8(value).is_err() {
                        return false;
                    }
                }
            }
        }
        i += stride;
    }
    true
}
