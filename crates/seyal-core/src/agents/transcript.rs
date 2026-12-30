//! `thread.transcript`: the last assistant messages of an agent, read on demand from the
//! provider's own transcript file. Not Seyal's record of anything: a claim from a file the
//! provider wrote, labelled as such.
//!
//! The file is named only by the agent's own hook (`hooks.transcript_field` of its manifest entry,
//! delivered through the pane's authenticated `pane.report`) and kept privately on the agent
//! record; a caller never supplies a path and no reply ever carries one. Every read re-checks the
//! path against the kind's `transcript.roots`, opens it without following links or blocking, and
//! confirms the opened descriptor refers to a regular file owned by this user. Only
//! the last 1 MiB is read; only the assistant text the manifest selects is returned (never tool
//! input or output, never thinking), masked, bounded per message and in total. Design:
//! `docs/design/agent-transcript-read.md`.

use std::{
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};

use super::manifest::TranscriptProfile;
use crate::{
    platform::clip,
    redact::scrub,
    runtime::{CallResult, Runtime, err},
};

/// The tail of the file that is read, and the longest line that is parsed.
const TAIL_BYTES: u64 = 1 << 20;
const MAX_LINE: usize = 256 * 1024;
/// One message is cut to this; all messages together to `MAX_TOTAL`.
const MAX_ENTRY: usize = 8 * 1024;
const MAX_TOTAL: usize = 64 * 1024;
/// Messages per call: default 1, at most 20.
const MAX_MESSAGES: u64 = 20;
/// The longest path a hook may name.
const MAX_PATH: usize = 4096;
const CURSOR_PREFIX: u64 = 64 * 1024;
const APPEND_LIMIT: u64 = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppendCursor {
    pub dev: u64,
    pub ino: u64,
    pub len: u64,
    pub prefix_sha256: String,
}

pub(crate) fn append_cursor(
    path: &str,
    profile: &TranscriptProfile,
    home: Option<&Path>,
) -> Result<AppendCursor, Refusal> {
    use std::os::unix::fs::MetadataExt;
    let roots = resolve_roots(&profile.roots, home);
    let mut file = open_confined(path, &roots)?;
    let meta = file.metadata().map_err(|_| Refusal::Unreadable)?;
    let from = meta.len().saturating_sub(CURSOR_PREFIX);
    file.seek(SeekFrom::Start(from))
        .map_err(|_| Refusal::Unreadable)?;
    let mut prefix = Vec::new();
    file.take(meta.len() - from)
        .read_to_end(&mut prefix)
        .map_err(|_| Refusal::Unreadable)?;
    Ok(AppendCursor {
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.len(),
        prefix_sha256: crate::work::sha256_hex(&prefix),
    })
}

/// Why a file was not read. The caller sees only `reason`, so a refusal says nothing about what
/// exists outside the roots.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The path is not absolute, has `..`, is not `.jsonl` or is too long.
    BadPath,
    /// The path is not under any configured root.
    Outside,
    /// Not a regular file (a link, a FIFO, a device, a directory).
    NotRegular,
    /// Missing or unreadable.
    Unreadable,
    /// The opened file is not owned by this user.
    Changed,
    /// This platform cannot check ownership and identity.
    #[cfg(not(unix))]
    Unsupported,
}

/// What was read: the newest messages, oldest first.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Extract {
    pub entries: Vec<String>,
    pub truncated: bool,
}

/// A provider session names its own file, either directly or in a dated rollout.
pub(crate) fn belongs_to_session(named: &crate::agent::TranscriptRef, id: &str) -> bool {
    if !super::launch::resume_id_ok(id) {
        return false;
    }
    let path = Path::new(&named.path);
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let dated = stem
        .strip_prefix("rollout-")
        .and_then(|s| s.split_at_checked(20))
        .filter(|(date, session)| {
            session.len() == 36
                && session.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                })
                && date
                    .bytes()
                    .zip(b"0000-00-00T00-00-00-")
                    .all(|(b, pattern)| {
                        if *pattern == b'0' {
                            b.is_ascii_digit()
                        } else {
                            b == *pattern
                        }
                    })
        });
    dated.map_or(stem, |(_, session)| session) == id
}

/// Expand the configured roots without resolving any links.
fn resolve_roots(roots: &[String], home: Option<&Path>) -> Vec<PathBuf> {
    roots
        .iter()
        .filter_map(|r| match r.strip_prefix("~/") {
            Some(rest) => Some(home.filter(|h| h.is_absolute())?.join(rest)),
            None => Some(PathBuf::from(r)),
        })
        .collect()
}

/// Walk from the filesystem root to the configured root, then to the file, using
/// directory descriptors so a replaced parent cannot redirect a subsequent open.
#[cfg(unix)]
fn open_confined(path: &str, roots: &[PathBuf]) -> Result<std::fs::File, Refusal> {
    use rustix::fs::{Mode, OFlags, open, openat};
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;

    let named = Path::new(path);
    if path.len() > MAX_PATH
        || path.contains('\0')
        || !named.is_absolute()
        || named
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        || named.extension().and_then(|e| e.to_str()) != Some("jsonl")
    {
        return Err(Refusal::BadPath);
    }
    let (root, relative) = roots
        .iter()
        .filter_map(|root| {
            named
                .strip_prefix(root)
                .ok()
                .map(|relative| (root, relative))
        })
        .find(|(_, relative)| !relative.as_os_str().is_empty())
        .ok_or(Refusal::Outside)?;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let dir_flags = flags | OFlags::DIRECTORY;
    let refuse = |e| match e {
        rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => Refusal::NotRegular,
        _ => Refusal::Unreadable,
    };
    let mut dir = open("/", dir_flags, Mode::empty()).map_err(refuse)?;
    for component in root
        .components()
        .skip(1)
        .chain(relative.parent().ok_or(Refusal::BadPath)?.components())
    {
        let Component::Normal(name) = component else {
            return Err(Refusal::BadPath);
        };
        dir = openat(&dir, name, dir_flags, Mode::empty()).map_err(refuse)?;
    }
    let name = relative.file_name().ok_or(Refusal::BadPath)?;
    let file = std::fs::File::from(openat(&dir, name, flags, Mode::empty()).map_err(refuse)?);
    let opened = file.metadata().map_err(|_| Refusal::Unreadable)?;
    if !opened.is_file() {
        return Err(Refusal::NotRegular);
    }
    if opened.uid() != rustix::process::geteuid().as_raw() {
        return Err(Refusal::Changed);
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_confined(_path: &str, _roots: &[PathBuf]) -> Result<std::fs::File, Refusal> {
    Err(Refusal::Unsupported)
}

/// The last `TAIL_BYTES` of the file, from a line start: when the file is longer, whatever comes
/// before the first newline of the tail is a partial line and is dropped.
fn tail(file: &mut std::fs::File) -> Result<Vec<u8>, Refusal> {
    let unreadable = |_| Refusal::Unreadable;
    let len = file.metadata().map_err(unreadable)?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    // One byte early: if it is a newline, the tail starts on a whole line.
    let from = start.saturating_sub(1);
    file.seek(SeekFrom::Start(from)).map_err(unreadable)?;
    let mut buf = Vec::new();
    file.take(TAIL_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(unreadable)?;
    if start > 0 {
        match buf.iter().position(|b| *b == b'\n') {
            Some(i) => {
                buf.drain(..=i);
            }
            None => buf.clear(),
        }
    }
    Ok(buf)
}

/// The value at `path` (object keys, outermost first).
fn at<'a>(v: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.get(k.as_str()))
}

/// The first record must identify the same provider session, even if the filename looks valid.
fn check_session_header(
    file: &mut std::fs::File,
    profile: &TranscriptProfile,
    session: Option<&str>,
) -> Result<(), Refusal> {
    let Some(keys) = &profile.session_path else {
        return Ok(());
    };
    let session = session
        .filter(|id| super::launch::resume_id_ok(id))
        .ok_or(Refusal::Changed)?;
    let mut record = Vec::new();
    BufReader::new(file.take((MAX_LINE + 1) as u64))
        .read_until(b'\n', &mut record)
        .map_err(|_| Refusal::Unreadable)?;
    if !record.ends_with(b"\n") || record.len() > MAX_LINE {
        return Err(Refusal::Changed);
    }
    let header: Value = serde_json::from_slice(&record).map_err(|_| Refusal::Changed)?;
    if at(&header, keys).and_then(Value::as_str) != Some(session) {
        return Err(Refusal::Changed);
    }
    Ok(())
}

pub(crate) fn valid_session_header(
    path: &str,
    profile: &TranscriptProfile,
    home: Option<&Path>,
    session: &str,
) -> bool {
    open_confined(path, &resolve_roots(&profile.roots, home))
        .and_then(|mut file| check_session_header(&mut file, profile, Some(session)))
        .is_ok()
}

/// The assistant text of one transcript line, if the profile selects the line and it has any.
fn line_text(line: &Value, p: &TranscriptProfile) -> Option<String> {
    if at(line, &p.select.path)?.as_str()? != p.select.equals {
        return None;
    }
    let text = match at(line, &p.text.path)? {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|i| {
                i["type"]
                    .as_str()
                    .is_some_and(|t| p.text.item_types.iter().any(|x| x == t))
            })
            .filter_map(|i| i[p.text.field.as_str()].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

/// Reads the newest `limit` assistant messages of the transcript at `path` under `profile`.
/// `literals` are the session's secret literals; text is masked before it is cut.
pub(crate) fn read(
    path: &str,
    profile: &TranscriptProfile,
    home: Option<&Path>,
    provider_session: Option<&str>,
    limit: usize,
    literals: &[String],
) -> Result<Extract, Refusal> {
    let roots = resolve_roots(&profile.roots, home);
    if roots.is_empty() {
        return Err(Refusal::Outside);
    }
    let mut file = open_confined(path, &roots)?;
    check_session_header(&mut file, profile, provider_session)?;
    let bytes = tail(&mut file)?;
    let texts: Vec<String> = bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty() && l.len() <= MAX_LINE)
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .filter_map(|v| line_text(&v, profile))
        .collect();
    let (mut entries, mut total, mut truncated) = (Vec::new(), 0, false);
    for raw in texts.iter().rev().take(limit.max(1)) {
        let masked = scrub(raw, literals);
        let cut = clip(&masked, MAX_ENTRY);
        truncated |= cut.len() < masked.len();
        if total + cut.len() > MAX_TOTAL {
            truncated = true;
            break;
        }
        total += cut.len();
        entries.push(cut);
    }
    entries.reverse();
    Ok(Extract { entries, truncated })
}

/// Extracts one assistant message only when the manifest declares exact per-line provider
/// session and turn fields that match the independently joined submission.
#[cfg(test)]
pub(crate) fn read_bound_reply(
    path: &str,
    profile: &TranscriptProfile,
    home: Option<&Path>,
    provider_session: &str,
    provider_turn: &str,
    literals: &[String],
) -> Result<Option<String>, Refusal> {
    let Some(boundary) = &profile.reply else {
        return Ok(None);
    };
    let roots = resolve_roots(&profile.roots, home);
    if roots.is_empty() {
        return Err(Refusal::Outside);
    }
    let mut file = open_confined(path, &roots)?;
    let bytes = tail(&mut file)?;
    if !bytes.ends_with(b"\n") {
        return Ok(None);
    }
    let mut found = None;
    let mut matches = 0usize;
    let records: Vec<_> = bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty() && line.len() <= MAX_LINE)
        .collect();
    for (index, bytes) in records.iter().enumerate() {
        let Ok(line) = serde_json::from_slice::<Value>(bytes) else {
            continue;
        };
        if at(&line, &boundary.session_path).and_then(Value::as_str) != Some(provider_session)
            || at(&line, &boundary.turn_path).and_then(Value::as_str) != Some(provider_turn)
        {
            continue;
        }
        if let Some(text) = line_text(&line, profile) {
            matches += 1;
            if index + 1 != records.len() {
                return Ok(None);
            }
            found = Some(crate::agents::sanitize(
                &scrub(&text, literals),
                MAX_ENTRY,
                true,
            ));
        }
    }
    Ok((matches == 1).then_some(found).flatten())
}

pub(crate) fn read_bound_reply_after(
    path: &str,
    profile: &TranscriptProfile,
    home: Option<&Path>,
    cursor: &AppendCursor,
    provider_session: &str,
    provider_turn: &str,
    literals: &[String],
) -> Result<Option<String>, Refusal> {
    use std::os::unix::fs::MetadataExt;
    let Some(boundary) = &profile.reply else {
        return Ok(None);
    };
    let roots = resolve_roots(&profile.roots, home);
    let mut file = open_confined(path, &roots)?;
    check_session_header(&mut file, profile, Some(provider_session))?;
    let meta = file.metadata().map_err(|_| Refusal::Unreadable)?;
    if meta.dev() != cursor.dev || meta.ino() != cursor.ino || meta.len() < cursor.len {
        return Err(Refusal::Changed);
    }
    let from = cursor.len.saturating_sub(CURSOR_PREFIX);
    file.seek(SeekFrom::Start(from))
        .map_err(|_| Refusal::Unreadable)?;
    let mut prefix = Vec::new();
    (&mut file)
        .take(cursor.len - from)
        .read_to_end(&mut prefix)
        .map_err(|_| Refusal::Unreadable)?;
    if crate::work::sha256_hex(&prefix) != cursor.prefix_sha256 {
        return Err(Refusal::Changed);
    }
    let appended = meta.len() - cursor.len;
    if appended == 0 || appended > APPEND_LIMIT {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(cursor.len))
        .map_err(|_| Refusal::Unreadable)?;
    let mut bytes = Vec::with_capacity(appended as usize);
    file.take(appended)
        .read_to_end(&mut bytes)
        .map_err(|_| Refusal::Unreadable)?;
    if bytes.len() as u64 != appended || !bytes.ends_with(b"\n") {
        return Ok(None);
    }
    let records: Vec<_> = bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .collect();
    let mut found = None;
    let mut matches = 0usize;
    for (index, record) in records.iter().enumerate() {
        if record.len() > MAX_LINE {
            return Ok(None);
        }
        let Ok(line) = serde_json::from_slice::<Value>(record) else {
            return Ok(None);
        };
        if at(&line, &boundary.session_path).and_then(Value::as_str) != Some(provider_session)
            || at(&line, &boundary.turn_path).and_then(Value::as_str) != Some(provider_turn)
        {
            continue;
        }
        if let Some(text) = line_text(&line, profile) {
            matches += 1;
            if index + 1 != records.len() {
                return Ok(None);
            }
            found = Some(crate::agents::sanitize(
                &scrub(&text, literals),
                MAX_ENTRY,
                true,
            ));
        }
    }
    Ok((matches == 1).then_some(found).flatten())
}

fn unavailable(agent: &str, reason: &str) -> CallResult {
    Ok(json!({"agent": agent, "available": false, "reason": reason}))
}

/// The `thread.transcript` action. The lineage gate decides for the name before this runs; the
/// rule is decided again for the record the name resolves to, and the path is read from that
/// same record, so a rename or a reused name in between cannot redirect the read.
pub(crate) fn thread_transcript(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let agent = crate::runtime::str_arg(p, "agent")?;
    let limit = match &p["limit"] {
        Value::Null => 1,
        v => v
            .as_u64()
            .ok_or_else(|| err("invalid_params", "limit is a whole number of messages"))?
            .clamp(1, MAX_MESSAGES),
    } as usize;
    let occupant = rt
        .reachable_occupant(agent)?
        .ok_or_else(|| err("not_found", format!("no agent {agent}")))?;
    let (named, provider_session) = rt.with_occupant(agent, &occupant, |a| {
        (
            a.transcript.clone(),
            a.transcript_session().map(str::to_owned),
        )
    })?;
    let Some(named) = named else {
        return unavailable(agent, "no transcript has been reported for this agent");
    };
    let Some(profile) = rt.x_inner(|i| {
        i.manifest
            .active
            .kind(&named.kind)
            .and_then(|k| k.transcript.clone())
    }) else {
        return unavailable(agent, "this agent kind has no transcript profile");
    };
    if profile.session_path.is_none()
        && !provider_session
            .as_deref()
            .is_some_and(|id| belongs_to_session(&named, id))
    {
        return unavailable(agent, "the transcript file is not available");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let result = read(
        &named.path,
        &profile,
        home.as_deref(),
        provider_session.as_deref(),
        limit,
        &rt.redactions(),
    );
    // A rename, takeover or transcript pointer replacement during file I/O must not publish a
    // reply under the old occupant's identity.
    let still_same = rt
        .reachable_occupant(agent)
        .ok()
        .flatten()
        .is_some_and(|current| {
            current == occupant
                && rt
                    .with_occupant(agent, &current, |a| {
                        a.transcript_session() == provider_session.as_deref()
                            && a.transcript.as_ref().is_some_and(|again| {
                                again.kind == named.kind && again.path == named.path
                            })
                    })
                    .unwrap_or(false)
        });
    let same_profile = rt.x_inner(|i| {
        i.manifest
            .active
            .kind(&named.kind)
            .and_then(|kind| kind.transcript.as_ref())
            == Some(&profile)
    });
    if !still_same || !same_profile {
        return unavailable(agent, "the agent changed while its transcript was read");
    }
    match result {
        Ok(x) => Ok(json!({
            "agent": agent,
            "available": true,
            "entries": x.entries.iter().map(|t| json!({"text": t})).collect::<Vec<_>>(),
            "truncated": x.truncated,
            "source": "transcript",
            "note": "a claim from the provider's file",
        })),
        #[cfg(not(unix))]
        Err(Refusal::Unsupported) => unavailable(agent, "not supported on this platform"),
        Err(_) => unavailable(agent, "the transcript file is not available"),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    fn read(
        path: &str,
        profile: &TranscriptProfile,
        home: Option<&Path>,
        limit: usize,
        literals: &[String],
    ) -> Result<Extract, Refusal> {
        super::read(path, profile, home, None, limit, literals)
    }

    use crate::agents::manifest::Manifest;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    /// A private directory for one test with a `.claude/projects` root inside it.
    struct Home(PathBuf, PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let d = crate::test_support::root().join(format!("sytr-{}-{name}", std::process::id()));
            let _ = crate::test_support::remove_own(&d);
            fs::create_dir_all(d.join(".claude/projects/p")).unwrap();
            fs::create_dir_all(d.join(".codex/sessions/2026")).unwrap();
            Home(fs::canonicalize(&d).unwrap(), d)
        }
        fn file(&self, rel: &str, body: &[u8]) -> String {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
            p.to_str().unwrap().to_string()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = crate::test_support::remove_own(&self.1);
        }
    }

    /// The shipped profiles, by shape: lines with `message.role` and lines with `payload.role`.
    fn profile(shape: &str) -> TranscriptProfile {
        let first = if shape == "message" {
            "message"
        } else {
            "payload"
        };
        Manifest::builtin()
            .kinds
            .into_values()
            .filter_map(|k| k.transcript)
            .find(|t| {
                t.session_path.is_none() && t.select.path.first().map(String::as_str) == Some(first)
            })
            .expect("a built-in kind reads this shape")
    }

    /// Built-in kinds that carry a transcript profile, in name order: the kind names are manifest
    /// data and are not spelled in this file.
    fn kinds_with_profile() -> Vec<String> {
        let mut names: Vec<String> = Manifest::builtin()
            .kinds
            .into_iter()
            .filter(|(_, k)| k.transcript.is_some())
            .map(|(n, _)| n)
            .collect();
        names.sort();
        names
    }

    fn claude_line(text: &str) -> String {
        json!({"type": "assistant", "message": {"role": "assistant",
            "content": [{"type": "text", "text": text}]}})
        .to_string()
    }

    fn read_claude(h: &Home, path: &str, limit: usize) -> Result<Extract, Refusal> {
        read(path, &profile("message"), Some(&h.0), limit, &[])
    }

    const GOOD: &str = ".claude/projects/p/s.jsonl";

    #[test]
    fn a_dated_rollout_matches_only_its_full_session_id() {
        let named = crate::agent::TranscriptRef {
            kind: String::new(),
            path:
                "/sessions/rollout-2026-12-20T01-02-03-11111111-2222-4333-8444-555555555555.jsonl"
                    .into(),
        };
        assert!(belongs_to_session(
            &named,
            "11111111-2222-4333-8444-555555555555"
        ));
        assert!(!belongs_to_session(&named, "555555555555"));
        assert!(!belongs_to_session(
            &named,
            "rollout-2026-12-20T01-02-03-11111111-2222-4333-8444-555555555555"
        ));
    }

    #[test]
    fn a_file_under_the_root_is_read_and_anything_else_is_refused() {
        let h = Home::new("confine");
        let ok = h.file(GOOD, format!("{}\n", claude_line("hello")).as_bytes());
        assert_eq!(read_claude(&h, &ok, 1).unwrap().entries, ["hello"]);

        // Outside the root.
        let other = h.file("elsewhere/s.jsonl", claude_line("x").as_bytes());
        assert_eq!(read_claude(&h, &other, 1), Err(Refusal::Outside));
        // `..` in the path, even when it ends up inside the root.
        let dots = format!("{}/.claude/projects/p/../p/s.jsonl", h.0.display());
        assert_eq!(read_claude(&h, &dots, 1), Err(Refusal::BadPath));
        // Relative, wrong extension, NUL, too long.
        assert_eq!(
            read_claude(&h, ".claude/projects/p/s.jsonl", 1),
            Err(Refusal::BadPath)
        );
        let txt = h.file(".claude/projects/p/s.txt", b"{}");
        assert_eq!(read_claude(&h, &txt, 1), Err(Refusal::BadPath));
        assert_eq!(read_claude(&h, "/a\0b.jsonl", 1), Err(Refusal::BadPath));
        let long = format!("/{}.jsonl", "a".repeat(MAX_PATH));
        assert_eq!(read_claude(&h, &long, 1), Err(Refusal::BadPath));
        // Missing.
        let gone = format!("{}/.claude/projects/p/none.jsonl", h.0.display());
        assert_eq!(read_claude(&h, &gone, 1), Err(Refusal::Unreadable));
    }

    #[test]
    fn a_missing_home_or_root_reads_nothing() {
        let h = Home::new("noroot");
        let ok = h.file(GOOD, claude_line("hello").as_bytes());
        let p = profile("message");
        assert_eq!(read(&ok, &p, None, 1, &[]), Err(Refusal::Outside));
        let bare = Path::new("relative-home");
        assert_eq!(read(&ok, &p, Some(bare), 1, &[]), Err(Refusal::Outside));
    }

    #[test]
    fn links_are_never_followed_out_of_the_roots() {
        let h = Home::new("links");
        let target = h.file("secret/s.jsonl", claude_line("TOPSECRET").as_bytes());
        // A final symlink, even one that points inside the root.
        let inside = h.file(GOOD, claude_line("fine").as_bytes());
        let link = h.0.join(".claude/projects/p/link.jsonl");
        symlink(&inside, &link).unwrap();
        assert_eq!(
            read_claude(&h, link.to_str().unwrap(), 1),
            Err(Refusal::NotRegular)
        );
        let escape = h.0.join(".claude/projects/p/escape.jsonl");
        symlink(&target, &escape).unwrap();
        assert_eq!(
            read_claude(&h, escape.to_str().unwrap(), 1),
            Err(Refusal::NotRegular)
        );
        // A directory link that leaves the root.
        symlink(h.0.join("secret"), h.0.join(".claude/projects/out")).unwrap();
        let via = h.0.join(".claude/projects/out/s.jsonl");
        assert_eq!(
            read_claude(&h, via.to_str().unwrap(), 1),
            Err(Refusal::NotRegular)
        );
        // A symlink to an in-root directory is also refused.
        symlink(
            h.0.join(".claude/projects/p"),
            h.0.join(".claude/projects/in"),
        )
        .unwrap();
        let via = h.0.join(".claude/projects/in/s.jsonl");
        assert_eq!(
            read_claude(&h, via.to_str().unwrap(), 1),
            Err(Refusal::NotRegular)
        );
    }

    #[test]
    fn a_fifo_is_refused_at_once() {
        let h = Home::new("fifo");
        let fifo = h.0.join(".claude/projects/p/pipe.jsonl");
        let made = crate::childenv::run_bounded(
            &["mkfifo", fifo.to_str().unwrap()],
            None,
            std::time::Duration::from_secs(5),
            4096,
        )
        .expect("mkfifo starts");
        assert_eq!(made.code, Some(0), "mkfifo: {}", made.out);
        // Nothing has the other end open: opening it for reading blocking would hang forever.
        assert_eq!(
            read_claude(&h, fifo.to_str().unwrap(), 1),
            Err(Refusal::NotRegular)
        );
    }

    #[test]
    fn only_the_last_mebibyte_is_read_and_its_partial_first_line_dropped() {
        let h = Home::new("tail");
        let user = |i: usize| {
            json!({"type": "user", "message": {"role": "user",
                "content": format!("filler-{i} {}", "p".repeat(900))}})
            .to_string()
        };
        // The only assistant message is at the very start, 5 MiB before the end.
        let mut body = Vec::new();
        body.extend(claude_line("ANCIENT").as_bytes());
        body.push(b'\n');
        let mut i = 0;
        while body.len() < 5 * 1024 * 1024 {
            body.extend(user(i).as_bytes());
            body.push(b'\n');
            i += 1;
        }
        let path = h.file(GOOD, &body);
        assert!(read_claude(&h, &path, 20).unwrap().entries.is_empty());
        // What was read: at most the last mebibyte, from a whole line.
        let roots = resolve_roots(&profile("message").roots, Some(&h.0));
        let mut f = open_confined(&path, &roots).unwrap();
        let got = tail(&mut f).unwrap();
        assert!(got.len() as u64 <= TAIL_BYTES, "{}", got.len());
        assert!(
            got.starts_with(b"{\"message\":{\"content\":\"filler-"),
            "a partial line got through"
        );
        assert!(got.ends_with(b"\n"));
        // A tail that is one long unfinished line yields nothing; a short file is read whole.
        let one = h.file(
            ".claude/projects/p/one.jsonl",
            claude_line(&"z".repeat(1_100_000)).as_bytes(),
        );
        assert!(read_claude(&h, &one, 1).unwrap().entries.is_empty());
        let short = h.file(
            ".claude/projects/p/short.jsonl",
            claude_line("whole").as_bytes(),
        );
        assert_eq!(read_claude(&h, &short, 1).unwrap().entries, ["whole"]);
    }

    #[test]
    fn oversize_and_malformed_lines_are_skipped() {
        let h = Home::new("skip");
        let mut body = Vec::new();
        body.extend(b"not json\n{\"message\": \n\n");
        body.extend(claude_line("kept one").as_bytes());
        body.push(b'\n');
        body.extend(claude_line(&"B".repeat(MAX_LINE)).as_bytes());
        body.push(b'\n');
        body.extend(b"{\"message\":{\"role\":\"assistant\",\"content\":7}}\n");
        body.extend(b"{\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"mine\"}]}}\n");
        body.extend(claude_line("kept two").as_bytes());
        let path = h.file(GOOD, &body);
        let got = read_claude(&h, &path, 20).unwrap();
        assert_eq!(got.entries, ["kept one", "kept two"]);
        assert!(!got.truncated);
    }

    #[test]
    fn only_assistant_text_comes_back_for_a_claude_like_transcript() {
        let h = Home::new("message-shape");
        let lines = [
            json!({"type": "user", "message": {"role": "user", "content": "USERWORDS"}}),
            json!({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "THINKING"},
                {"type": "text", "text": "first answer"},
                {"type": "tool_use", "name": "Bash", "input": {"command": "TOOLINPUT"}},
            ]}}),
            json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "content": "TOOLOUTPUT"}]}}),
            json!({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "text", "text": "part a"}, {"type": "text", "text": "part b"}]}}),
            json!({"type": "summary", "summary": "SUMMARY"}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let path = h.file(GOOD, body.as_bytes());
        let two = read_claude(&h, &path, 2).unwrap();
        assert_eq!(two.entries, ["first answer", "part a\npart b"]);
        let last = read_claude(&h, &path, 1).unwrap();
        assert_eq!(last.entries, ["part a\npart b"]);
        let text = serde_json::to_string(&two.entries).unwrap();
        for banned in [
            "USERWORDS",
            "THINKING",
            "TOOLINPUT",
            "TOOLOUTPUT",
            "SUMMARY",
        ] {
            assert!(!text.contains(banned), "{banned} leaked");
        }
    }

    #[test]
    fn qualified_reply_needs_exact_manifest_session_and_turn_fields() {
        let h = Home::new("qualified-reply");
        let mut profile = profile("message");
        profile.reply = Some(crate::agents::manifest::TranscriptReplyProfile {
            session_path: vec!["sessionId".into()],
            turn_path: vec!["turnId".into()],
        });
        let path = h.file(
            GOOD,
            format!(
                "{}\n{}\n{}\n",
                json!({"sessionId":"s","turnId":"old","type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"stale"}]}}),
                json!({"sessionId":"other","turnId":"t","type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"foreign"}]}}),
                json!({"sessionId":"s","turnId":"t","type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"current"}]}}),
            )
            .as_bytes(),
        );
        assert_eq!(
            read_bound_reply(&path, &profile, Some(&h.0), "s", "t", &[]).unwrap(),
            Some("current".into())
        );
        assert_eq!(
            read_bound_reply(&path, &profile, Some(&h.0), "s", "missing", &[]).unwrap(),
            None
        );
        profile.reply = None;
        assert_eq!(
            read_bound_reply(&path, &profile, Some(&h.0), "s", "t", &[]).unwrap(),
            None
        );
    }

    #[test]
    fn append_cursor_rejects_rotation_truncation_prefix_changes_and_duplicate_replies() {
        let h = Home::new("append-cursor");
        let mut profile = profile("message");
        profile.reply = Some(crate::agents::manifest::TranscriptReplyProfile {
            session_path: vec!["sessionId".into()],
            turn_path: vec!["turnId".into()],
        });
        let path = h.file(GOOD, b"{\"role\":\"user\",\"text\":\"old\"}\n");
        let cursor = append_cursor(&path, &profile, Some(&h.0)).unwrap();
        let reply = json!({"sessionId":"s","turnId":"t","type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"reply"}]}}).to_string();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(format!("{reply}\n").as_bytes())
            .unwrap();
        assert_eq!(
            read_bound_reply_after(&path, &profile, Some(&h.0), &cursor, "s", "t", &[]).unwrap(),
            Some("reply".into())
        );

        let replaced = append_cursor(&path, &profile, Some(&h.0)).unwrap();
        std::fs::write(&path, b"short\n").unwrap();
        assert_eq!(
            read_bound_reply_after(&path, &profile, Some(&h.0), &replaced, "s", "t", &[]),
            Err(Refusal::Changed)
        );

        let rotated_path = h.file(GOOD, b"stable prefix\n");
        let rotated_path = std::path::PathBuf::from(rotated_path);
        let rotated_text = rotated_path.to_str().unwrap();
        let rotated_cursor = append_cursor(rotated_text, &profile, Some(&h.0)).unwrap();
        let parked = rotated_path.with_extension("parked");
        std::fs::rename(&rotated_path, &parked).unwrap();
        std::fs::write(&rotated_path, b"stable prefix\n").unwrap();
        assert_eq!(
            read_bound_reply_after(
                rotated_text,
                &profile,
                Some(&h.0),
                &rotated_cursor,
                "s",
                "t",
                &[]
            ),
            Err(Refusal::Changed)
        );

        let edited_path = h.file(GOOD, b"guarded prefix\n");
        let edited_path = std::path::PathBuf::from(edited_path);
        let edited_text = edited_path.to_str().unwrap();
        let edited_cursor = append_cursor(edited_text, &profile, Some(&h.0)).unwrap();
        let mut edit = std::fs::OpenOptions::new()
            .write(true)
            .open(&edited_path)
            .unwrap();
        edit.write_all(b"X").unwrap();
        edit.sync_all().unwrap();
        assert_eq!(
            read_bound_reply_after(
                edited_text,
                &profile,
                Some(&h.0),
                &edited_cursor,
                "s",
                "t",
                &[]
            ),
            Err(Refusal::Changed)
        );

        let duplicate = h.file(GOOD, format!("{reply}\n{reply}\n").as_bytes());
        let start = append_cursor(&duplicate, &profile, Some(&h.0)).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&duplicate)
            .unwrap()
            .write_all(format!("{reply}\n{reply}\n").as_bytes())
            .unwrap();
        assert_eq!(
            read_bound_reply_after(&duplicate, &profile, Some(&h.0), &start, "s", "t", &[])
                .unwrap(),
            None
        );
    }

    #[test]
    fn only_assistant_text_comes_back_for_a_codex_like_transcript() {
        let h = Home::new("payload-shape");
        let lines = [
            json!({"type": "session_meta", "payload": {"id": "SESSIONMETA"}}),
            json!({"type": "response_item", "payload": {"type": "message", "role": "user",
                "content": [{"type": "input_text", "text": "USERWORDS"}]}}),
            json!({"type": "response_item", "payload": {"type": "function_call",
                "name": "shell", "arguments": "TOOLINPUT"}}),
            json!({"type": "response_item", "payload": {"type": "reasoning", "summary": "THINKING"}}),
            json!({"type": "response_item", "payload": {"type": "message", "role": "assistant",
                "content": [{"type": "output_text", "text": "codex answer"}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let path = h.file(".codex/sessions/2026/rollout.jsonl", body.as_bytes());
        let got = read(&path, &profile("payload"), Some(&h.0), 5, &[]).unwrap();
        assert_eq!(got.entries, ["codex answer"]);
        // The codex profile does not open claude's root.
        let claude = h.file(GOOD, claude_line("x").as_bytes());
        assert_eq!(
            read(&claude, &profile("payload"), Some(&h.0), 1, &[]),
            Err(Refusal::Outside)
        );
    }

    #[test]
    fn header_binding_compares_the_first_record_on_every_confined_open() {
        let home = Home::new("header-session");
        let mut profile = profile("message");
        profile.session_path = Some(vec!["meta".into(), "id".into()]);
        let header = |id| json!({"meta": {"id": id}}).to_string();
        let body = |id, word| format!("{}\n{}\n", header(id), claude_line(word));
        let rel = ".claude/projects/p/dated-short-id.jsonl";
        let path = home.file(rel, body("provider-id", "own answer").as_bytes());
        let read = |path: &str, id| super::read(path, &profile, Some(&home.0), id, 1, &[]);
        assert!(valid_session_header(
            &path,
            &profile,
            Some(&home.0),
            "provider-id"
        ));
        assert_eq!(
            read(&path, Some("provider-id")).unwrap().entries,
            ["own answer"]
        );
        assert_eq!(read(&path, None), Err(Refusal::Changed));
        assert_eq!(read(&path, Some("Provider-id")), Err(Refusal::Changed));

        let replacement = home.file(
            ".claude/projects/p/replacement.jsonl",
            body("foreign", "other answer").as_bytes(),
        );
        fs::rename(replacement, &path).unwrap();
        assert_eq!(read(&path, Some("provider-id")), Err(Refusal::Changed));

        for invalid in [
            format!("{{}}\n{}\n", body("provider-id", "later record")),
            header("provider-id"),
            format!("{}{}\n", header("provider-id"), " ".repeat(MAX_LINE)),
        ] {
            home.file(rel, invalid.as_bytes());
            assert_eq!(read(&path, Some("provider-id")), Err(Refusal::Changed));
        }
        let link = home.0.join(".claude/projects/p/link.jsonl");
        symlink(&path, &link).unwrap();
        assert_eq!(
            read(link.to_str().unwrap(), Some("provider-id")),
            Err(Refusal::NotRegular)
        );
    }

    #[test]
    fn text_is_masked_before_it_is_cut_and_the_output_is_bounded() {
        let h = Home::new("mask");
        let secret = ["sk-SENTINEL", "0123456789abcdefghij"].concat();
        let mut body = String::new();
        body.push_str(&claude_line(&format!(
            "key {secret} and CUSTOMLITERAL here\n"
        )));
        body.push('\n');
        let path = h.file(GOOD, body.as_bytes());
        let got = read(
            &path,
            &profile("message"),
            Some(&h.0),
            1,
            &["customliteral".into()],
        )
        .unwrap();
        assert_eq!(got.entries.len(), 1);
        assert!(!got.entries[0].contains(&secret), "{:?}", got.entries);
        assert!(!got.entries[0].to_lowercase().contains("customliteral"));
        assert!(got.entries[0].contains("[redacted]"));

        // 20 messages of 20 KiB each: each is cut to 8 KiB, and the total stays under 64 KiB.
        let mut big = String::new();
        for i in 0..30 {
            big.push_str(&claude_line(&format!("{i:02}{}", "w ".repeat(10_000))));
            big.push('\n');
        }
        let path = h.file(".claude/projects/p/big.jsonl", big.as_bytes());
        let got = read_claude(&h, &path, 20).unwrap();
        let sum: usize = got.entries.iter().map(String::len).sum();
        assert!(got.truncated);
        assert!(sum <= MAX_TOTAL, "{sum}");
        assert!(got.entries.iter().all(|e| e.len() <= MAX_ENTRY));
        // The newest messages are the ones kept, oldest of them first.
        assert!(got.entries.last().unwrap().starts_with("29"));
        assert!(got.entries.len() >= 2 && got.entries[0] < got.entries[1]);
        // A message that fits is not marked cut.
        let one = read_claude(&h, &h.file(GOOD, claude_line("short").as_bytes()), 1).unwrap();
        assert!(!one.truncated);
    }

    #[test]
    fn a_multibyte_message_is_cut_on_a_character_boundary() {
        let h = Home::new("utf8");
        let path = h.file(GOOD, claude_line(&"é".repeat(9000)).as_bytes());
        let got = read_claude(&h, &path, 1).unwrap();
        assert!(got.truncated);
        assert!(got.entries[0].len() <= MAX_ENTRY && got.entries[0].chars().all(|c| c == 'é'));
    }

    /// The built-in manifest with the claude entry's profile changed, validated.
    fn accepted(
        change: impl FnOnce(&mut TranscriptProfile, &mut crate::agents::manifest::HookProfile),
    ) -> bool {
        let mut m = Manifest::builtin();
        let k = m.kinds.get_mut(&kinds_with_profile()[0]).unwrap();
        change(k.transcript.as_mut().unwrap(), k.hooks.as_mut().unwrap());
        m.validate().is_ok()
    }

    #[test]
    fn a_profile_with_bad_paths_or_roots_is_not_valid_manifest_data() {
        assert!(accepted(|_, _| {}));
        for bad in ["relative/dir", "/", "~/", "~/../x", "/a/../b", "/x\ny"] {
            assert!(
                !accepted(|t, _| t.roots = vec![bad.to_string()]),
                "{bad:?} was accepted"
            );
        }
        assert!(!accepted(|t, _| t.roots = vec![]));
        assert!(!accepted(|t, _| t.roots = vec!["~/a".into(); 5]));
        assert!(!accepted(|t, _| t.select.path = vec![]));
        assert!(!accepted(|t, _| t.select.path = vec!["a b".into()]));
        assert!(!accepted(|t, _| t.select.equals = String::new()));
        assert!(!accepted(|t, _| t.text.item_types = vec![]));
        assert!(!accepted(|t, _| t.text.field = "x/y".into()));
        assert!(!accepted(
            |_, h| h.transcript_field = Some("not/plain".into())
        ));
        assert!(accepted(|t, h| {
            t.roots = vec!["~/ok".into(), "/var/ok".into()];
            h.transcript_field = Some("path".into());
        }));
    }

    #[test]
    fn changing_what_may_be_read_needs_approval() {
        let store = crate::agents::manifest::Store::default();
        let names = kinds_with_profile();
        let mut m = Manifest::builtin();
        m.kinds
            .get_mut(&names[0])
            .unwrap()
            .transcript
            .as_mut()
            .unwrap()
            .roots = vec!["~/other".to_string()];
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(store.exec_changes(&text), [names[0].clone()]);
        let mut m = Manifest::builtin();
        m.kinds
            .get_mut(&names[1])
            .unwrap()
            .hooks
            .as_mut()
            .unwrap()
            .transcript_field = Some("other_path".into());
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(store.exec_changes(&text), [names[1].clone()]);
        let same = serde_json::to_string(&Manifest::builtin()).unwrap();
        assert!(store.exec_changes(&same).is_empty());
        // A new kind counts when it declares anything it runs, installs or reads.
        let new_kind = |entry: serde_json::Value| {
            serde_json::json!({"version": 1, "kinds": {"zeta": entry}}).to_string()
        };
        assert_eq!(
            store.exec_changes(&new_kind(serde_json::json!({"command": ["sh"]}))),
            ["zeta"]
        );
        let mut t = Manifest::builtin();
        let profile = t
            .kinds
            .get_mut(&names[0])
            .unwrap()
            .transcript
            .take()
            .unwrap();
        assert_eq!(
            store.exec_changes(&new_kind(serde_json::json!({"transcript": profile}))),
            ["zeta"]
        );
        assert!(
            store
                .exec_changes(&new_kind(serde_json::json!({"process_names": ["z"]})))
                .is_empty()
        );
    }
}
