//! Undo one hunk of the diff a person has on screen, in the working file only: the index, HEAD
//! and branches are never touched.
//!
//! The file must still hold exactly the bytes of the tree that diff was read from. The result is
//! spliced from the raw blobs, never applied as patch text, so line endings and a missing final
//! newline survive byte for byte. Whatever cannot be done exactly is refused. A checkpoint is
//! taken and compared before the write, and the file is replaced by a rename.

use std::{
    ffi::OsString,
    fs::Metadata,
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::{Value, json};

use super::{checkpoint_create, git, private_ref, snapshot_tree};
use crate::{childenv, gitsafe, proto::ErrorBody, runtime::err, sync::LockExt};

/// The largest file, before and after, that is rewritten.
const MAX_FILE: usize = 8 << 20;

/// What the working file is taken back to.
pub(crate) enum Source<'a> {
    /// One hunk of the diff from `base` to the tree, named by its `@@` line.
    Hunk { base: &'a str, hunk: &'a str },
    /// The file as checkpoint `from` holds it: the way back from an undone hunk.
    Checkpoint { from: &'a str },
}

/// A checked change, not yet made.
pub(crate) struct Plan {
    root: PathBuf,
    file: String,
    /// The bytes the working file must hold.
    expected: Vec<u8>,
    result: Vec<u8>,
}

fn unsupported(why: impl Into<String>) -> ErrorBody {
    err("unsupported", why)
}

fn stale() -> ErrorBody {
    err(
        "stale",
        "the file or the diff changed since it was read; reload the changes",
    )
}

fn run(root: &Path, args: &[&str]) -> Result<String, ErrorBody> {
    git(root, args, None).map_err(|e| err("git_failed", e))
}

/// `id` must be a full object id of an object that is still there and is a `kind`.
fn object(root: &Path, id: &str, kind: &str) -> Result<(), ErrorBody> {
    let full = matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
    match full.then(|| git(root, &["cat-file", "-t", id], None)) {
        Some(Ok(found)) if found == kind => Ok(()),
        _ => Err(stale()),
    }
}

/// The mode of the regular file `file` in `tree`.
fn mode_in(root: &Path, tree: &str, file: &str) -> Result<String, ErrorBody> {
    let entry = run(
        root,
        &["--literal-pathspecs", "ls-tree", "-z", tree, "--", file],
    )?;
    match entry.split(' ').next() {
        Some(mode @ ("100644" | "100755")) => Ok(mode.into()),
        _ => Err(unsupported(format!("{file} is not a regular file there"))),
    }
}

/// The exact bytes of `tree:file`, refused when they cannot be rewritten exactly.
fn blob(root: &Path, tree: &str, file: &str) -> Result<Vec<u8>, ErrorBody> {
    let mut c = gitsafe::command(root, gitsafe::Profile::Read);
    c.args(gitsafe::read_args(&[
        "cat-file",
        "blob",
        &format!("{tree}:{file}"),
    ]));
    let o = childenv::run_output(c, childenv::LOCAL_TIMEOUT, MAX_FILE)
        .map_err(|e| err("git_failed", format!("git: {e}")))?;
    if o.timed_out {
        return Err(err("git_failed", "git did not finish and was stopped"));
    }
    if !o.complete {
        return Err(unsupported(format!("{file} is too large")));
    }
    if !o.success() {
        return Err(unsupported(format!("{file} is not there")));
    }
    if o.stdout.contains(&0) {
        return Err(unsupported(format!("{file} is a binary file")));
    }
    Ok(o.stdout)
}

/// Attributes under which what git stores is not what is in the file.
fn plain_attributes(root: &Path, file: &str) -> Result<(), ErrorBody> {
    let out = run(
        root,
        &[
            "check-attr",
            "-z",
            "filter",
            "ident",
            "working-tree-encoding",
            "--",
            file,
        ],
    )?;
    let words: Vec<&str> = out.split('\0').collect();
    for found in words.as_chunks::<3>().0 {
        if !matches!(found[2], "unspecified" | "unset") {
            return Err(unsupported(format!(
                "{file} is converted by the {} attribute",
                found[1]
            )));
        }
    }
    Ok(())
}

/// Refuses bytes that git would store differently from how they are written (line endings,
/// `core.autocrlf`, `text` and `eol`), by hashing them both ways.
fn stored_as_written(root: &Path, file: &str, bytes: &[u8]) -> Result<(), ErrorBody> {
    let failed = |e: std::io::Error| err("git_failed", format!("git: {e}"));
    let dir = std::env::temp_dir().join(format!(
        "seyal-undo-{}",
        crate::private::random_hex(12).map_err(failed)?
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(failed)?;
    let input = dir.join("bytes");
    let ids = crate::private::write(&input, bytes)
        .map_err(failed)
        .and_then(|()| {
            let path = format!("--path={file}");
            [path.as_str(), "--no-filters"]
                .into_iter()
                .map(|how| {
                    let mut c = gitsafe::command(root, gitsafe::Profile::Read);
                    c.args(["hash-object", how, "--stdin"]);
                    let stdin = std::fs::File::open(&input).map_err(failed)?;
                    childenv::run_output_from(c, stdin.into(), childenv::LOCAL_TIMEOUT, 256)
                        .map_err(failed)
                        .map(|o| (o.success() && o.complete).then_some(o.stdout))
                })
                .collect::<Result<Vec<_>, _>>()
        });
    let _ = std::fs::remove_dir_all(&dir);
    match ids?.as_slice() {
        [Some(filtered), Some(raw)] if filtered == raw => Ok(()),
        _ => Err(unsupported(format!(
            "the line endings of {file} are converted by git"
        ))),
    }
}

/// The working file, only when it can be replaced without changing anything but its bytes.
fn working(root: &Path, file: &str) -> Result<(PathBuf, Vec<u8>, Metadata), ErrorBody> {
    let mut path = root.to_path_buf();
    let mut parts = file.split('/').peekable();
    let meta = loop {
        let Some(part) = parts.next() else {
            return Err(stale());
        };
        path.push(part);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| stale())?;
        if meta.file_type().is_symlink() {
            return Err(unsupported(format!("{file} is reached through a link")));
        }
        if parts.peek().is_none() {
            break meta;
        }
        if !meta.is_dir() {
            return Err(stale());
        }
    };
    if !meta.is_file() {
        return Err(unsupported(format!("{file} is not a regular file")));
    }
    if meta.nlink() != 1 {
        return Err(unsupported(format!("{file} has more than one name")));
    }
    if meta.uid() != crate::platform::sys::euid() || meta.mode() & 0o7000 != 0 {
        return Err(unsupported(format!(
            "{file} has an owner or mode bits a rewrite would lose"
        )));
    }
    let bytes = crate::private::read_regular(&path, MAX_FILE as u64 + 1).ok_or_else(stale)?;
    if bytes.len() > MAX_FILE {
        return Err(unsupported(format!("{file} is too large")));
    }
    Ok((path, bytes, meta))
}

/// `-a[,b]` or `+c[,d]` of an `@@` line, as (first line index, line count).
fn range(word: &str, sign: char) -> Option<(usize, usize)> {
    let word = word.strip_prefix(sign)?;
    let (start, count) = match word.split_once(',') {
        Some((a, b)) => (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?),
        None => (word.parse().ok()?, 1),
    };
    // An empty range names the line before it.
    let index = if count == 0 {
        start
    } else {
        start.checked_sub(1)?
    };
    Some((index, count))
}

/// The `@@ -a,b +c,d @@` prefix of a hunk line, without the text git puts after it.
fn prefix(line: &str) -> Option<&str> {
    let end = line.get(2..)?.find("@@")? + 4;
    line.starts_with("@@ ").then(|| &line[..end])
}

type Ranges = ((usize, usize), (usize, usize));

fn ranges(prefix: &str) -> Option<Ranges> {
    let mut words = prefix.split(' ').skip(1);
    Some((range(words.next()?, '-')?, range(words.next()?, '+')?))
}

/// `new` with the hunk at `chosen` taken back to `old`. `hunks` must account for every
/// difference between the two, or nothing is built.
fn splice(old: &[u8], new: &[u8], hunks: &[Ranges], chosen: usize) -> Option<Vec<u8>> {
    let lines = |bytes| <[u8]>::split_inclusive(bytes, |b| *b == b'\n').collect::<Vec<_>>();
    let (old, new): (Vec<&[u8]>, Vec<&[u8]>) = (lines(old), lines(new));
    let (mut a, mut c) = (0, 0);
    for ((os, on), (ns, nn)) in hunks {
        if old.get(a..*os)? != new.get(c..*ns)? {
            return None;
        }
        (a, c) = (os.checked_add(*on)?, ns.checked_add(*nn)?);
        old.get(*os..a)?;
        new.get(*ns..c)?;
    }
    if old.get(a..)? != new.get(c..)? {
        return None;
    }
    let ((os, on), (ns, nn)) = *hunks.get(chosen)?;
    let mut out = new[..ns].concat();
    out.extend(old[os..os + on].concat());
    out.extend(new[ns + nn..].concat());
    Some(out)
}

/// The bytes of `tree:file` with one hunk of the diff from `base` undone, and those of the tree.
fn without_hunk(
    root: &Path,
    file: &str,
    tree: &str,
    base: &str,
    hunk: &str,
) -> Result<(Vec<u8>, Vec<u8>), ErrorBody> {
    object(root, base, "commit")?;
    let wanted = prefix(hunk)
        .filter(|p| ranges(p).is_some())
        .ok_or_else(|| err("invalid_params", "hunk must be an @@ line of the diff"))?;
    // The whole diff, so that a rename is seen as one.
    let raw = run(
        root,
        &["diff", "--raw", "-z", "-M", "--no-abbrev", base, tree, "--"],
    )?;
    let mut words = raw.split('\0');
    let mut found = None;
    while let Some(entry) = words.next() {
        let Some(info) = entry.strip_prefix(':') else {
            break;
        };
        let info: Vec<&str> = info.split(' ').collect();
        let &[old_mode, new_mode, _, _, status] = info.as_slice() else {
            break;
        };
        let first = words.next().unwrap_or_default();
        let second = (status.starts_with('R') || status.starts_with('C'))
            .then(|| words.next().unwrap_or_default());
        if first == file || second == Some(file) {
            found = Some((old_mode == new_mode, status));
        }
    }
    match found {
        None => return Err(err("not_found", format!("{file} is not in that diff"))),
        Some((true, "M")) => {}
        Some(_) => {
            return Err(unsupported(format!(
                "only a change to the content of an existing file can be undone; {file} was added, deleted, renamed or changed type or mode"
            )));
        }
    }
    mode_in(root, tree, file)?;
    let (old, new) = (blob(root, base, file)?, blob(root, tree, file)?);
    let diff = run(
        root,
        &[
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            base,
            tree,
            "--",
            file,
        ],
    )?;
    let shown: Vec<&str> = diff.lines().filter_map(prefix).collect();
    let chosen: Vec<usize> = (0..shown.len()).filter(|i| shown[*i] == wanted).collect();
    let &[chosen] = chosen.as_slice() else {
        return Err(if shown.is_empty() {
            unsupported(format!("git shows no lines for {file}"))
        } else {
            stale()
        });
    };
    let inexact = || unsupported(format!("the diff of {file} cannot be undone exactly"));
    let all = shown
        .iter()
        .map(|p| ranges(p))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(inexact)?;
    let result = splice(&old, &new, &all, chosen).ok_or_else(inexact)?;
    Ok((new, result))
}

/// The bytes of `tree:file` and of the file in checkpoint `from`.
fn as_checkpoint(
    root: &Path,
    file: &str,
    tree: &str,
    from: &str,
) -> Result<(Vec<u8>, Vec<u8>), ErrorBody> {
    if !super::valid(from) {
        return Err(err("invalid_params", "bad checkpoint id"));
    }
    let commit = git(
        root,
        &[
            "rev-parse",
            "--verify",
            &private_ref(format_args!("cp/{from}^{{commit}}")),
        ],
        None,
    )
    .map_err(|_| err("not_found", format!("no checkpoint {from}")))?;
    super::check_same_root(root, &commit).map_err(|e| err("denied", e.to_string()))?;
    if mode_in(root, tree, file)? != mode_in(root, &commit, file)? {
        return Err(unsupported(format!("the mode of {file} differs")));
    }
    Ok((blob(root, tree, file)?, blob(root, &commit, file)?))
}

/// Checks everything that can be checked before anything is written.
pub(crate) fn plan(
    root: &Path,
    file: &str,
    tree: &str,
    source: &Source<'_>,
) -> Result<Plan, ErrorBody> {
    if !super::file_ok(file) {
        return Err(err("invalid_params", "bad file"));
    }
    object(root, tree, "tree")?;
    let (expected, result) = match source {
        Source::Hunk { base, hunk } => without_hunk(root, file, tree, base, hunk)?,
        Source::Checkpoint { from } => as_checkpoint(root, file, tree, from)?,
    };
    if result.len() > MAX_FILE {
        return Err(unsupported(format!("{file} would be too large")));
    }
    plain_attributes(root, file)?;
    let (_, now, _) = working(root, file)?;
    if now != expected {
        let lf = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
        return Err(if lf(&now) == lf(&expected) {
            unsupported(format!("the line endings of {file} are converted by git"))
        } else {
            stale()
        });
    }
    stored_as_written(root, file, &result)?;
    Ok(Plan {
        root: root.to_path_buf(),
        file: file.into(),
        expected,
        result,
    })
}

/// A file beside the one being replaced, removed unless it took its place.
struct Temp(Option<PathBuf>);

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Writes the planned bytes beside the file, checks the file once more and renames over it.
fn replace(plan: &Plan) -> Result<PathBuf, ErrorBody> {
    let cannot = |e: std::io::Error| unsupported(format!("could not rewrite {}: {e}", plan.file));
    let (path, _, meta) = working(&plan.root, &plan.file)?;
    let mut name = OsString::from(".seyal-undo-");
    name.push(crate::private::random_hex(8).map_err(cannot)?);
    let beside = path.with_file_name(name);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&beside)
        .map_err(cannot)?;
    let mut temp = Temp(Some(beside.clone()));
    out.set_permissions(std::fs::Permissions::from_mode(meta.mode() & 0o777))
        .map_err(cannot)?;
    out.write_all(&plan.result).map_err(cannot)?;
    out.sync_all().map_err(cannot)?;
    let made = out.metadata().map_err(cannot)?;
    if (made.uid(), made.gid()) != (meta.uid(), meta.gid()) {
        return Err(unsupported(format!(
            "rewriting {} would change its owner or group",
            plan.file
        )));
    }
    let (_, now, _) = working(&plan.root, &plan.file)?;
    if now != plan.expected {
        return Err(stale());
    }
    std::fs::rename(&beside, &path).map_err(cannot)?;
    temp.0 = None;
    if let Some(dir) = path.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(path)
}

/// Makes a planned change. `path` is the directory the caller named, for the way back.
pub(crate) fn apply(path: &Path, plan: &Plan) -> Result<Value, ErrorBody> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.locked();
    let Plan { root, file, .. } = plan;
    // So that a file that changed since the check leaves no checkpoint.
    if working(root, file)?.1 != plan.expected {
        return Err(stale());
    }
    let safety = checkpoint_create(root, "pre-undo").map_err(|e| err("git_failed", e))?;
    // The way back is only as good as what the checkpoint holds.
    let held = blob(
        root,
        &private_ref(format_args!("cp/{safety}^{{tree}}")),
        file,
    )?;
    if held != plan.expected {
        return Err(stale());
    }
    let written = replace(plan)?;
    // The file has changed: from here on nothing is an error that would hide the checkpoint.
    let read_back = crate::private::read_regular(&written, MAX_FILE as u64 + 1)
        .is_some_and(|b| b == plan.result);
    let after = snapshot_tree(root).ok();
    let undo = after.as_ref().map(|after| {
        json!({"action": "changes.revert_hunk",
            "params": {"path": path, "file": file, "tree": after, "from": safety}})
    });
    Ok(
        json!({"file": file, "safety_checkpoint": safety, "verified": read_back && undo.is_some(),
        "undo": undo}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk(line: &str) -> Ranges {
        ranges(prefix(line).unwrap()).unwrap()
    }

    #[test]
    fn a_hunk_is_spliced_by_bytes_with_line_endings_and_no_final_newline_kept() {
        let old = b"a\r\nb\r\nc\r\nd\ne";
        let new = b"a\r\nB\r\nc\r\nd\nE\n";
        let hunks = [hunk("@@ -2 +2 @@ fn x"), hunk("@@ -5 +5 @@")];
        assert_eq!(
            splice(old, new, &hunks, 0).unwrap(),
            b"a\r\nb\r\nc\r\nd\nE\n"
        );
        assert_eq!(splice(old, new, &hunks, 1).unwrap(), b"a\r\nB\r\nc\r\nd\ne");
        // Lines added at the start and removed at the end.
        let (old, new) = (b"x\ny\n".as_slice(), b"n\nx\n".as_slice());
        let hunks = [hunk("@@ -0,0 +1 @@"), hunk("@@ -2 +2,0 @@")];
        assert_eq!(splice(old, new, &hunks, 0).unwrap(), b"x\n");
        assert_eq!(splice(old, new, &hunks, 1).unwrap(), b"n\nx\ny\n");
    }

    #[test]
    fn a_file_changed_after_the_check_is_stale_and_leaves_no_checkpoint() {
        let d = std::fs::canonicalize(crate::test_support::unique_dir("hunk-stale")).unwrap();
        let ok = |args: &[&str]| run(&d, args).unwrap();
        ok(&["init", "-q", "--template=", "-b", "main"]);
        std::fs::write(d.join("f"), "a\n").unwrap();
        ok(&["add", "f"]);
        ok(&["commit", "-qm", "init"]);
        std::fs::write(d.join("f"), "b\n").unwrap();
        let tree = snapshot_tree(&d).unwrap();
        let base = ok(&["rev-parse", "HEAD"]);
        let source = Source::Hunk {
            base: &base,
            hunk: "@@ -1 +1 @@",
        };
        let planned = plan(&d, "f", &tree, &source).unwrap();
        std::fs::write(d.join("f"), "c\n").unwrap();
        assert_eq!(apply(&d, &planned).unwrap_err().code, "stale");
        assert_eq!(ok(&["for-each-ref"]).matches("/cp/").count(), 0);
        assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "c\n");
    }

    #[test]
    fn hunks_that_do_not_account_for_every_difference_build_nothing() {
        let (old, new) = (b"a\nb\nc\n".as_slice(), b"A\nb\nC\n".as_slice());
        assert_eq!(splice(old, new, &[hunk("@@ -1 +1 @@")], 0), None);
        assert_eq!(splice(old, new, &[hunk("@@ -9 +9 @@")], 0), None);
        assert_eq!(prefix("+@@ -1 +1 @@"), None);
        assert_eq!(prefix("@@ -1,2 +3 @@ @@ x"), Some("@@ -1,2 +3 @@"));
        assert!(range("-0", '-').is_none());
    }
}
