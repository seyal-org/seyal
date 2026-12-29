//! A remote-tracking reflog can show an update made by a push. It does not identify the
//! writer. Only that exact Git reason qualifies. Fetches, URL pushes and API writes are
//! never inferred from a changed remote tip. Remote URLs and raw reasons are never stored.
use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::git::{Anchor, MAX_REWRITES, leaf};
use crate::{
    runtime::Runtime,
    vcs::{self, run_refs::oid},
};

const ENTRY_LIMIT: usize = 128;
const EVENT_LIMIT: usize = 24;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    pub complete: bool,
    // Per-reference newest entry including time. Retain just hashes of names and entries.
    tips: BTreeMap<String, String>,
    available: bool,
}

struct Entry<'a> {
    remote: &'a str,
    branch: &'a str,
    at_ms: u64,
    new: &'a str,
    is_push: bool,
    key: String,
    mark: String,
}

fn records(raw: &str) -> impl Iterator<Item = Entry<'_>> {
    raw.lines().filter_map(|line| {
        let mut parts = line.splitn(3, '\t');
        let (name, unix) = parts
            .next()?
            .strip_prefix("refs/remotes/")?
            .strip_suffix('}')?
            .rsplit_once("@{")?;
        let (remote, branch) = name.split_once('/')?;
        let new = parts.next()?;
        let reason = parts.next()?;
        if !oid(new)
            || remote.is_empty()
            || branch.is_empty()
            || name.len() > 512
            || name.chars().any(char::is_control)
        {
            return None;
        }
        let key = super::super::sha_hex(&[name])[..24].to_owned();
        let mark = super::super::sha_hex(&[unix, new, reason])[..24].to_owned();
        Some(Entry {
            remote,
            branch,
            at_ms: unix.parse::<u64>().ok()?.checked_mul(1000)?,
            new,
            is_push: reason == "update by push",
            key,
            mark,
        })
    })
}

fn log(path: &Path) -> Option<String> {
    vcs::git(
        path,
        &[
            "log",
            "-g",
            "--date=unix",
            "--format=%gD%x09%H%x09%gs",
            "--max-count=129",
            "--remotes",
            "--",
        ],
        None,
    )
    .ok()
}

impl Cursor {
    fn from_log(raw: Option<&str>) -> Self {
        let mut cursor = Self {
            complete: raw.is_some(),
            available: raw.is_some(),
            tips: BTreeMap::new(),
        };
        if let Some(raw) = raw {
            let mut read = 0usize;
            for event in records(raw).take(ENTRY_LIMIT) {
                read += 1;
                cursor.tips.entry(event.key).or_insert(event.mark);
            }
            if raw.lines().count() > read {
                cursor.complete = false;
            }
        }
        cursor
    }
    pub(super) fn baseline(path: &Path) -> Self {
        Self::from_log(log(path).as_deref())
    }
    pub(super) fn valid(&self) -> bool {
        self.tips.len() <= ENTRY_LIMIT
            && self.tips.iter().all(|(k, v)| {
                [k, v]
                    .into_iter()
                    .all(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            })
    }
}

// Distinguish unrelated histories from a failed ancestry check.
fn rewritten(path: &Path, old: &str, new: &str) -> Option<bool> {
    if !oid(old) || !oid(new) {
        return None;
    }
    let mut cmd = crate::gitsafe::command(path, crate::gitsafe::Profile::Read);
    cmd.args(["merge-base", "--is-ancestor", old, new]);
    let out = crate::childenv::run_output(cmd, crate::childenv::LOCAL_TIMEOUT, 8192).ok()?;
    if !out.complete || out.timed_out {
        return None;
    }
    match out.code? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

impl Runtime {
    pub(super) fn collect_pushes(
        &self,
        id: &str,
        index: usize,
        root: &Path,
        anchor: &mut Anchor,
    ) -> io::Result<Vec<Value>> {
        let Some(raw) = log(root) else {
            anchor.remote.complete = false;
            return Ok(Vec::new());
        };
        let mut current = Cursor::from_log(Some(&raw));
        let previous = &anchor.remote;
        current.complete &= previous.complete;
        let mut events = Vec::new();
        if previous.available {
            let entries = records(&raw).take(ENTRY_LIMIT).collect::<Vec<_>>();
            let mut seen = std::collections::BTreeSet::new();
            let mut new_entries = Vec::new();
            for (pos, item) in entries.iter().enumerate() {
                if seen.contains(&item.key) {
                    continue;
                }
                if previous.tips.get(&item.key) == Some(&item.mark) {
                    seen.insert(item.key.clone());
                    continue;
                }
                if item.is_push {
                    new_entries.push((pos, item));
                }
            }
            for (pos, item) in new_entries.into_iter().rev() {
                // If we lost our previous boundary through reflog expiry, do not re-emit
                // old pushes as new. A newly seen ref is eligible only with a complete scan.
                if !seen.contains(&item.key)
                    && (previous.tips.contains_key(&item.key) || !previous.complete)
                {
                    current.complete = false;
                    continue;
                }
                if events.len() >= EVENT_LIMIT {
                    current.complete = false;
                    break;
                }
                let old = entries[pos + 1..]
                    .iter()
                    .find(|e| e.key == item.key)
                    .map(|e| e.new);
                let rewrite = old.and_then(|old| rewritten(root, old, item.new));
                let mut pinned = None;
                if let (Some(true), Some(old)) = (rewrite, old) {
                    if !anchor.rewritten.iter().any(|s| s == old) {
                        if anchor.rewritten.len() >= MAX_REWRITES {
                            return Err(io::ErrorKind::StorageFull.into());
                        }
                        anchor.rewritten.push(old.to_owned());
                    }
                    pinned = Some(crate::vcs::private_ref(format_args!(
                        "runs/{id}/{}",
                        leaf(index, &format!("rewritten/{old}"))
                    )));
                }
                events.push(json!({"worktree":index,"remote":self.scrub_text(item.remote),"branch":self.scrub_text(item.branch),
                    "old":old,"new":item.new,"at_ms":item.at_ms,"rewritten":rewrite,"pinned_ref":pinned,
                    "exclusive_writer_verified":false}));
            }
        }
        anchor.remote = current;
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observes_only_tracking_pushes_and_keeps_no_free_form_reflog_text() {
        let oid = "a".repeat(40);
        let data = format!(
            "refs/remotes/origin/feature/foo@{{1781200111}}\t{oid}\tupdate by push\nrefs/remotes/origin/feature/foo@{{1781200110}}\t{oid}\tfetch by private user"
        );
        let refs = records(&data).collect::<Vec<_>>();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].branch, "feature/foo");
        assert!(refs[0].is_push && !refs[1].is_push);
        let cursor = Cursor::from_log(Some(&data));
        assert!(cursor.valid());
        assert!(
            !serde_json::to_string(&cursor)
                .unwrap()
                .contains("private user")
        );
    }
}
