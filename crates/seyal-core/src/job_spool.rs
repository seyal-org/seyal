//! On-disk spool for job logs (STATE-015): a bounded JSON-lines file per job so the log, its
//! timestamps and exit state survive a daemon restart. Retention is the job's own `retain_secs`;
//! the spool as a whole is capped by file count and bytes (oldest finished jobs go first).
//! A job that was still running when the daemon went away is loaded as `interrupted`: its log
//! is kept, its process is not claimed to be alive or dead.

use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};

use crate::jobs::{Chunk, Job};

/// One job file is compacted to the retained tail once it grows past this.
pub const MAX_FILE: u64 = 4 * 1024 * 1024;
/// A rewrite keeps everything held in memory when that fits in this much; otherwise (output that
/// escapes to several times its size) only the newest part that fits in `COMPACT_TO`, so the file
/// ends well below the cap and the next rewrite is a whole stretch of output away, not one read.
const KEEP_ALL_UNDER: u64 = MAX_FILE / 4 * 3;
const COMPACT_TO: u64 = MAX_FILE / 2;
/// The whole spool: at most this many files and bytes (finished jobs, oldest first, are dropped).
pub const MAX_FILES: usize = 128;
pub const MAX_TOTAL: u64 = 64 * 1024 * 1024;

pub fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jsonl"))
}

/// Appends to one job's file.
pub struct Writer {
    path: PathBuf,
    file: fs::File,
    bytes: u64,
    header: Value,
    /// Configured secret literals (F09): none of them is ever written to the file.
    literals: Vec<String>,
    /// The end of the output not yet written: a literal split across two reads is only complete
    /// once the next one arrives, so the last `longest literal - 1` characters wait for it.
    carry: std::collections::HashMap<&'static str, String>,
    /// Reads older than this sequence number were cut from the file by a rewrite (they may still
    /// be held in memory for a while).
    first_seq: u64,
    /// Rewrites so far (observable by tests: the number must stay proportional to output size).
    #[cfg(test)]
    compactions: u64,
    /// After a failed rewrite: no new attempt until the file is this long.
    retry_at: u64,
    /// Escaped bytes not written since the last rewrite attempt, because the file hit its hard
    /// limit while rewrites kept failing: after `MAX_FILE / 4` of them another attempt is made, so
    /// a disk that recovers is used again.
    skipped: u64,
    /// Test seam: faults injected into rewrites and finalization (`None` writes normally).
    #[cfg(test)]
    inject: Option<std::sync::Arc<dyn crate::private::Inject + Send + Sync>>,
}

/// `text` with the built-in credential shapes and the configured literals removed.
fn scrub(text: &str, literals: &[String]) -> String {
    crate::runtime::scripting::mask_literals(&crate::redact::redact(text), literals, "***")
}

fn line(v: &Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(v).unwrap_or_default();
    b.push(b'\n');
    b
}

/// Splits scrubbed text into what may be written now and the end held back for the next read.
fn split_hold(all: &str, hold: usize) -> (&str, &str) {
    let total = all.chars().count();
    let at = all
        .char_indices()
        .nth(total - total.min(hold))
        .map_or(all.len(), |(i, _)| i);
    all.split_at(at)
}

impl Writer {
    /// How many characters of the end of a read wait for the next one (longest literal - 1).
    fn hold(&self) -> usize {
        self.literals
            .iter()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0)
            .saturating_sub(1)
    }

    pub fn create(dir: &Path, id: &str, header: Value, literals: Vec<String>) -> Option<Writer> {
        fs::create_dir_all(dir).ok()?;
        let path = file(dir, id);
        let mut f = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .ok()?;
        let b = line(&header);
        f.write_all(&b).ok()?;
        Some(Writer {
            path,
            file: f,
            bytes: b.len() as u64,
            header,
            literals,
            carry: Default::default(),
            first_seq: 0,
            #[cfg(test)]
            compactions: 0,
            retry_at: 0,
            skipped: 0,
            #[cfg(test)]
            inject: None,
        })
    }

    /// The line for one read: the held-back end of this stream's previous read plus this one,
    /// scrubbed whole, minus a new held-back end. One carry per stream, so a secret split by output
    /// of the other stream (out, err, out) is still masked.
    fn emit(&mut self, c: &Chunk) -> Vec<u8> {
        let hold = self.hold();
        let mut text = self.carry.remove(c.stream).unwrap_or_default();
        text.push_str(&String::from_utf8_lossy(&c.data));
        let all = scrub(&text, &self.literals);
        let (now, later) = split_hold(&all, hold);
        if !later.is_empty() {
            self.carry.insert(c.stream, later.to_string());
        }
        line(&json!({"seq": c.seq, "ts_ms": c.ts_ms, "stream": c.stream, "text": now}))
    }

    /// Records the chunk just pushed onto `job`. Past the file cap the file is rewritten as the
    /// header plus the newest chunks still held in memory (see `compact`). If rewrites keep
    /// failing the file stops growing at twice the cap and the output is counted as dropped.
    /// Returns whether the file took it (false: the log on disk is missing output, or a rewrite
    /// could not be confirmed durable).
    pub fn append(&mut self, job: &Job, c: &Chunk) -> bool {
        let b = self.emit(c);
        let over_hard = self.bytes + b.len() as u64 > 2 * MAX_FILE;
        if self.bytes + b.len() as u64 > MAX_FILE
            && (self.bytes >= self.retry_at || over_hard && self.skipped >= MAX_FILE / 4)
        {
            self.skipped = 0;
            return self.compact(job);
        }
        if over_hard {
            self.skipped += b.len() as u64;
            return false;
        }
        if self.file.write_all(&b).is_ok() {
            self.bytes += b.len() as u64;
            true
        } else {
            false
        }
    }

    /// Rewrites the file from the chunks held in memory by replaying `append`'s own steps: one
    /// line per original read with its own sequence number, the carry threaded through so a
    /// secret split across any number of reads is masked, and only the final tail held back.
    /// Everything in memory is kept when it fits in `KEEP_ALL_UNDER`; otherwise (output that
    /// escapes to several times its size) the oldest reads are left out down to `COMPACT_TO`, so
    /// a restart can reload less than the live job holds: the difference is in `dropped`.
    /// Returns whether the file was replaced and confirmed durable.
    fn compact(&mut self, job: &Job) -> bool {
        #[cfg(test)]
        {
            self.compactions += 1;
        }
        self.carry.clear();
        let lines: Vec<Vec<u8>> = job.chunks.iter().map(|c| self.emit(c)).collect();
        let total: u64 = lines.iter().map(|l| l.len() as u64).sum();
        // Too much escaped output to keep it all: drop the oldest reads, remembered as omitted.
        let (mut skip, mut omitted) = (0, 0u64);
        if total + line(&self.header).len() as u64 > KEEP_ALL_UNDER {
            let mut size = total;
            while skip + 1 < lines.len() && size + 512 > COMPACT_TO {
                size -= lines[skip].len() as u64;
                omitted += job.chunks[skip].data.len() as u64;
                skip += 1;
            }
        }
        let mut header = self.header.clone();
        header["dropped"] = json!(job.dropped.saturating_add(omitted));
        let mut out = line(&header);
        for l in &lines[skip..] {
            out.extend_from_slice(l);
        }
        let healthy = crate::private::Healthy;
        #[cfg(test)]
        let inject: &dyn crate::private::Inject = self.inject.as_deref().unwrap_or(&healthy);
        #[cfg(not(test))]
        let inject: &dyn crate::private::Inject = &healthy;
        // A rewrite whose directory sync failed has still replaced the file: keep writing to the
        // new one (the old descriptor now points at an unlinked file), and report it as not
        // durable.
        let (replaced, durable) =
            match crate::private::write_injected(&self.path, &out, true, inject) {
                Ok(()) => (true, true),
                Err(e) => (crate::private::written_not_durable(&e), false),
            };
        if replaced
            && let Ok(f) = fs::OpenOptions::new()
                .append(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&self.path)
        {
            self.file = f;
            self.bytes = out.len() as u64;
            self.retry_at = 0;
            self.first_seq = job.chunks.get(skip).map_or(0, |c| c.seq);
            return durable;
        }
        // Not replaced: the old file stays. Replaced but not reopened: later writes go to the
        // unlinked old file and are lost (the caller marks the log failed). Either way, try again
        // only after it has grown by another stretch.
        self.retry_at = self.bytes + MAX_FILE / 4;
        false
    }

    /// How many times the file has been rewritten.
    #[cfg(test)]
    pub fn compactions(&self) -> u64 {
        self.compactions
    }

    pub fn finish(&mut self, job: &Job) -> std::io::Result<()> {
        // What was held back is complete now: written under sequence numbers no read used.
        let mut rest: Vec<(&'static str, String)> = self.carry.drain().collect();
        rest.sort();
        for (i, (stream, text)) in rest.into_iter().enumerate() {
            #[cfg(test)]
            self.finish_gate(crate::private::Step::Write)?;
            self.file.write_all(&line(
                &json!({"seq": job.next_seq + 1 + i as u64, "ts_ms": job.finished_ms, "stream": stream, "text": scrub(&text, &self.literals)}),
            ))?;
        }
        let end = json!({"end": true, "exit": job.exit, "signal": job.signal, "cancelled": job.cancelled,
            "finished_ms": job.finished_ms, "dropped": job.dropped.saturating_add(
                job.chunks.iter().filter(|c| c.seq < self.first_seq).map(|c| c.data.len() as u64).sum(),
            ), "total": job.dropped.saturating_add(job.kept as u64),
            "survivors": job.cancel.as_ref().map(|c| c.survivors.clone())});
        #[cfg(test)]
        self.finish_gate(crate::private::Step::Write)?;
        self.file.write_all(&line(&end))?;
        #[cfg(test)]
        self.finish_gate(crate::private::Step::Sync)?;
        self.file.sync_all()
    }

    #[cfg(test)]
    fn finish_gate(&self, step: crate::private::Step) -> std::io::Result<()> {
        use crate::private::Fault;
        match self
            .inject
            .as_ref()
            .and_then(|inject| inject.at(step, &self.path))
        {
            None => Ok(()),
            Some(Fault::Fail(kind)) => Err(kind.into()),
            Some(Fault::Crash) => Err(std::io::Error::other("injected crash during finalization")),
        }
    }
}

pub fn header(id: &str, job: &Job) -> Value {
    json!({"v": 1, "job": id, "argv": job.argv, "env_names": job.env_names,
        "started_ms": job.started_ms, "retain_secs": job.retain_secs, "pid": job.pid})
}

/// Removes every spool file (logs and set-aside `.corrupt` ones; temporaries of an interrupted rewrite are swept at the next start) except those
/// of the jobs in `keep` (still running). Returns what could not be removed, with the reason.
pub fn purge(dir: &Path, keep: &std::collections::HashSet<String>) -> Vec<String> {
    let mut failed = vec![];
    let Ok(rd) = fs::read_dir(dir) else {
        return failed;
    };
    for e in rd.flatten() {
        let p = e.path();
        let ours = p
            .extension()
            .is_some_and(|x| x == "jsonl" || x == "corrupt" || x == "tmp");
        let id = p.file_stem().map(|s| s.to_string_lossy().to_string());
        if !ours || id.as_ref().is_some_and(|i| keep.contains(i)) {
            continue;
        }
        if let Err(err) = fs::remove_file(&p)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            failed.push(format!("{}: {err}", p.display()));
        }
    }
    failed
}

/// Removes a job's file.
pub fn remove(dir: &Path, id: &str) {
    let _ = fs::remove_file(file(dir, id));
}

/// Reads the spool at daemon start. Expired jobs are deleted, the caps are enforced, corrupt files
/// are set aside, and a truncated final line (a crash mid-write) is ignored.
pub fn load(dir: &Path, now_ms: u64) -> Vec<(String, Job)> {
    crate::private::sweep_temps_in(dir);
    let Ok(rd) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut found: Vec<(String, Job, u64, u64)> = vec![];
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "tmp") {
            let _ = fs::remove_file(&p);
            continue;
        }
        if p.extension().is_none_or(|x| x != "jsonl") {
            continue;
        }
        let meta = e.metadata().ok();
        let Some(job) = parse(&p, meta.as_ref().and_then(|m| m.modified().ok())) else {
            let _ = fs::rename(&p, p.with_extension("corrupt"));
            continue;
        };
        let expired = job
            .1
            .finished_ms
            .is_some_and(|f| f.saturating_add(job.1.retain_secs.saturating_mul(1000)) < now_ms);
        if expired {
            let _ = fs::remove_file(&p);
            continue;
        }
        let size = meta.map_or(0, |m| m.len());
        let at = job.1.finished_ms.unwrap_or(job.1.started_ms);
        found.push((job.0, job.1, size, at));
    }
    // Newest first; whatever exceeds the caps is the oldest and goes.
    found.sort_by_key(|x| std::cmp::Reverse(x.3));
    let (mut total, mut keep) = (0u64, vec![]);
    for (id, job, size, _) in found {
        if keep.len() >= MAX_FILES || total + size > MAX_TOTAL {
            remove(dir, &id);
            continue;
        }
        total += size;
        keep.push((id, job));
    }
    keep
}

fn parse(path: &Path, mtime: Option<SystemTime>) -> Option<(String, Job)> {
    let text = fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let h: Value = serde_json::from_str(lines.next()?).ok()?;
    let id = h["job"].as_str()?.to_string();
    if h["v"] != 1
        || id.is_empty()
        || id.len() > 32
        || !id.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut job = Job {
        argv: h["argv"]
            .as_array()?
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        env_names: h["env_names"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        started_ms: h["started_ms"].as_u64()?,
        dropped: h["dropped"].as_u64().unwrap_or(0),
        retain_secs: h["retain_secs"].as_u64()?,
        pid: h["pid"].as_i64().unwrap_or(0) as i32,
        restored: true,
        ..Default::default()
    };
    let mut ended = false;
    let mut total: Option<u64> = None;
    for l in lines {
        // A torn last line is expected after a crash; stop at the first line that is not JSON.
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            break;
        };
        if v["end"] == true {
            job.exit = v["exit"].as_i64().map(|x| x as i32);
            job.signal = v["signal"].as_i64().map(|x| x as i32);
            job.cancelled = v["cancelled"] == true;
            job.finished_ms = v["finished_ms"].as_u64();
            job.dropped = v["dropped"].as_u64().unwrap_or(0);
            // The true size of the output (what the job held plus what it dropped): the file may
            // have missed reads that were later dropped from memory too, and counting those twice
            // would overstate `dropped`. Files from before this field keep their own count.
            total = v["total"].as_u64();
            ended = true;
            break;
        }
        let (Some(seq), Some(ts), Some(t)) =
            (v["seq"].as_u64(), v["ts_ms"].as_u64(), v["text"].as_str())
        else {
            break;
        };
        job.chunks.push_back(Chunk {
            seq,
            ts_ms: ts,
            stream: if v["stream"] == "stderr" {
                "stderr"
            } else {
                "stdout"
            },
            data: t.as_bytes().to_vec(),
        });
        job.kept += t.len();
        job.next_seq = job.next_seq.max(seq);
    }
    // The file can hold reads the live job had already dropped. A finished job's own count
    // covers those; for an interrupted one the trimmed reads are counted here.
    while job.kept > crate::jobs::MAX_OUTPUT {
        let c = job.chunks.pop_front()?;
        job.kept -= c.data.len();
        if !ended {
            job.dropped = job.dropped.saturating_add(c.data.len() as u64);
        }
    }
    if let Some(t) = total {
        job.dropped = t.saturating_sub(job.kept as u64);
    }
    if !ended {
        // The daemon went away mid-run: the end of the log is whatever reached the disk.
        job.interrupted = true;
        job.finished_ms = Some(
            mtime
                .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(job.started_ms, |d| d.as_millis() as u64),
        );
    }
    Some((id, job))
}

/// A monotonic instant `ms` milliseconds before now (for jobs finished before this start).
pub fn instant_ago(ms: u64) -> Instant {
    let now = Instant::now();
    now.checked_sub(Duration::from_millis(ms)).unwrap_or(now)
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn load_sweeps_dead_writers_temps_in_the_spool_and_nothing_else() {
        let d = crate::test_support::root().join(format!("spool-f11-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let dead = d.join(".j1.jsonl.tmp-999999999-0-0");
        let live = d.join(".j2.jsonl.tmp-1-0-0"); // pid 1 is alive
        let zero = d.join(".j3.jsonl.tmp-0-0-0"); // never judged
        let other = d.join("notes.txt");
        for f in [&dead, &live, &zero, &other] {
            fs::write(f, "x").unwrap();
        }
        let _ = load(&d, 0);
        assert!(!dead.exists());
        assert!(live.exists() && zero.exists() && other.exists());
        for f in [&live, &zero, &other] {
            let _ = fs::remove_file(f);
        }
        let _ = fs::remove_dir(&d);
    }

    #[test]
    fn a_symlink_at_the_job_file_is_not_followed() {
        let d = crate::test_support::root().join(format!("spool-f11b-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let victim = d.join("victim");
        fs::write(&victim, "SECRET").unwrap();
        std::os::unix::fs::symlink(&victim, file(&d, "j9")).unwrap();
        let header = json!({"v": 1});
        assert!(Writer::create(&d, "j9", header, vec![]).is_none());
        assert_eq!(fs::read(&victim).unwrap(), b"SECRET");
        let _ = fs::remove_file(file(&d, "j9"));
        let _ = fs::remove_file(&victim);
        let _ = fs::remove_dir(&d);
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::*;

    const S: &str = "SNTL-9b3f61c0e7a24d58";

    fn chunk(seq: u64, stream: &'static str, text: &str) -> Chunk {
        Chunk {
            seq,
            ts_ms: seq,
            stream,
            data: text.as_bytes().to_vec(),
        }
    }

    /// The text of the spool as a reader would see it: every line's text, in order, per stream.
    fn spooled(path: &Path) -> String {
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| v["text"].as_str().map(String::from))
            .collect()
    }

    #[test]
    fn compaction_masks_a_secret_split_between_two_chunks_and_across_the_next_append() {
        let d = crate::test_support::root().join(format!("spool-f09c-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut w = Writer::create(&d, "j1", json!({"v": 1}), vec![S.to_string()]).unwrap();
        let (a, b) = S.split_at(S.len() / 2);
        let mut job = Job::default();
        for (i, t) in ["lots of output\n", a, b, " and the end of the line"]
            .iter()
            .enumerate()
        {
            job.chunks.push_back(chunk(i as u64 + 1, "out", t));
        }
        // The file is rewritten from the held chunks: the two halves are scrubbed as one piece.
        w.compact(&job);
        let text = spooled(&file(&d, "j1"));
        assert!(!text.contains(S), "compaction wrote the secret: {text:?}");
        assert!(
            text.contains("***") && text.contains("lots of output"),
            "{text:?}"
        );
        // The tail the compaction held back is not lost, and a secret that straddles the
        // compaction and the next read is masked too.
        let mut job2 = Job::default();
        job2.chunks.push_back(chunk(10, "out", "x"));
        job2.chunks.push_back(chunk(11, "out", a));
        w.compact(&job2);
        job2.chunks.push_back(chunk(12, "out", b));
        let next = job2.chunks.back().unwrap();
        w.append(&job2, next);
        w.finish(&job2).unwrap();
        let text = spooled(&file(&d, "j1"));
        assert!(
            !text.contains(S),
            "a secret split across compaction and append leaked: {text:?}"
        );
        assert!(text.contains("***"));
        let _ = crate::test_support::remove_own(&d);
    }

    #[test]
    fn overlapping_patterns_mask_the_longer_one_whole() {
        let lits = vec!["abcd".to_string(), "abcdefgh".to_string()];
        assert_eq!(scrub("x abcdefgh y", &lits), "x *** y");
        assert_eq!(scrub("ABCD and AbCdEfGh", &lits), "*** and ***");
        // Overlap at different offsets: the union of both spans goes, whichever pattern is longer.
        let lits = vec!["zabc".to_string(), "abcdefgh".to_string()];
        assert_eq!(scrub("x zabcdefgh y", &lits), "x *** y");
        let lits = vec!["abcdefgh".to_string(), "fghz12".to_string()];
        assert_eq!(
            scrub("x abcdefghz12 y fghz12 abcdefgh", &lits),
            "x *** y *** ***"
        );
    }

    #[test]
    fn a_secret_split_by_the_other_stream_is_still_masked() {
        let d = crate::test_support::root().join(format!("spool-f09s-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut w = Writer::create(&d, "j1", json!({"v": 1}), vec![S.to_string()]).unwrap();
        let (a, b) = S.split_at(S.len() / 2);
        let mut job = Job::default();
        for (i, (stream, t)) in [("stdout", a), ("stderr", "E"), ("stdout", b)]
            .into_iter()
            .enumerate()
        {
            job.chunks.push_back(chunk(i as u64 + 1, stream, t));
            job.next_seq = i as u64 + 1;
            let c = job.chunks.back().unwrap();
            w.append(&job, c);
        }
        w.finish(&job).unwrap();
        // Per stream, as a reader of that stream sees it.
        let mut out = String::new();
        for l in fs::read_to_string(file(&d, "j1")).unwrap().lines() {
            let v: Value = serde_json::from_str(l).unwrap_or(Value::Null);
            if v["stream"] == "stdout" {
                out.push_str(v["text"].as_str().unwrap_or(""));
            }
        }
        assert!(!out.contains(S), "{out:?}");
        assert!(out.contains("***"), "{out:?}");
        let _ = crate::test_support::remove_own(&d);
    }

    /// What the live job holds is what a restart reloads: the compaction keeps one line per read
    /// with its own sequence number, so nothing is merged, dropped or duplicated.
    #[test]
    fn a_restart_after_compaction_reloads_the_same_reads_the_live_job_holds() {
        for literals in [vec![], vec![S.to_string()]] {
            let d = crate::test_support::root().join(format!(
                "spool-f09r-{}-{}",
                std::process::id(),
                literals.len()
            ));
            let _ = crate::test_support::remove_own(&d);
            let mut job = Job {
                retain_secs: 3600,
                ..Job::default()
            };
            let mut w = Writer::create(&d, "j1", header("j1", &job), literals.clone()).unwrap();
            // 5 MiB in 8 KiB reads: past the file cap several times, past the memory bound too.
            for i in 0..640u64 {
                job.next_seq += 1;
                let text = format!("{i:05} {}\n", "x".repeat(8 * 1024 - 7));
                job.chunks.push_back(chunk(job.next_seq, "stdout", &text));
                job.kept += text.len();
                while job.kept > crate::jobs::MAX_OUTPUT {
                    let c = job.chunks.pop_front().unwrap();
                    job.kept -= c.data.len();
                }
                let c = job.chunks.back().unwrap();
                w.append(&job, c);
            }
            job.finished_ms = Some(1);
            w.finish(&job).unwrap();
            let live: Vec<(u64, usize)> =
                job.chunks.iter().map(|c| (c.seq, c.data.len())).collect();
            let (_, back) = load(&d, 2).into_iter().next().expect("the spool reloads");
            let reloaded: Vec<(u64, usize)> =
                back.chunks.iter().map(|c| (c.seq, c.data.len())).collect();
            if literals.is_empty() {
                assert_eq!(reloaded, live, "a restart changed what the job holds");
            } else {
                // With a pattern the last few characters were held back and are written at the
                // end under their own sequence number, so the reload may hold one more small read
                // and, to stay in bounds, one fewer old one: the reads in common are identical.
                let last = live.last().unwrap().0;
                let common: Vec<_> = reloaded.iter().copied().filter(|r| r.0 <= last).collect();
                assert!(
                    live.ends_with(&common) && live.len() - common.len() <= 1,
                    "{common:?}"
                );
                assert!(reloaded.iter().filter(|r| r.0 > last).all(|r| r.1 <= 64));
            }
            // Strictly increasing: a cursor anywhere sees each read once.
            assert!(reloaded.windows(2).all(|p| p[0].0 < p[1].0));
            // No read grew past one read's size: a log reply built from them stays bounded.
            assert!(
                reloaded.iter().all(|r| r.1 <= 8 * 1024 + 8),
                "a read was merged"
            );
            let _ = crate::test_support::remove_own(&d);
        }
    }
}

#[cfg(test)]
mod write_failure_tests {
    use super::*;

    /// ARCH-F19-10: a log write that fails marks the job (shown in `core.health`).
    #[test]
    fn a_failed_log_write_marks_the_job() {
        let d = crate::test_support::root().join(format!("spool-f19w-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job::default();
        let mut w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        // A descriptor that cannot be written to.
        w.file = fs::File::open("/dev/null").unwrap();
        job.spool = Some(w);
        assert!(!job.spool_failed);
        job.push("stdout", b"hello");
        assert!(job.spool_failed);
        let _ = crate::test_support::remove_own(&d);
    }
}

#[cfg(test)]
mod compaction_tests {
    use super::*;
    use crate::private::{Fault, Inject, Step};

    /// Every rewrite fails at `step`.
    struct FailAt(Step);

    impl Inject for FailAt {
        fn at(&self, step: Step, _target: &Path) -> Option<Fault> {
            (step == self.0).then_some(Fault::Fail(std::io::ErrorKind::Other))
        }
    }

    fn fail_at(step: Step) -> Option<std::sync::Arc<dyn Inject + Send + Sync>> {
        Some(std::sync::Arc::new(FailAt(step)))
    }

    #[test]
    fn finalization_failures_report_unconfirmed_durability_separately_from_exit() {
        use crate::runtime::Runtime;
        use crate::sync::LockExt;
        use std::sync::{Arc, Condvar, Mutex};

        for (step, interrupted) in [(Step::Write, true), (Step::Sync, false)] {
            let dir = crate::test_support::root().join(format!("spool-finish-{step:?}"));
            let rt = Runtime::new();
            rt.call("job.list", json!({})).unwrap();
            let jobs = rt.packs.automation().jobs_for_test().unwrap();

            let mut job = Job {
                retain_secs: 3600,
                finished: Some(Instant::now()),
                finished_ms: Some(1),
                exit: Some(0),
                ..Job::default()
            };
            let mut writer = Writer::create(&dir, "j1", header("j1", &job), vec![]).unwrap();
            writer.inject = fail_at(step);
            job.spool = Some(writer);
            job.finish_spool();
            jobs.locked()
                .map
                .insert("j1".into(), Arc::new((Mutex::new(job), Condvar::new())));

            let live = rt.call("job.get", json!({"job": "j1"})).unwrap();
            assert_eq!(live["state"], "succeeded");
            assert_eq!(live["exit"], 0);
            let health = rt.call("core.health", json!({})).unwrap();
            assert!(
                health["write_failures"]
                    .as_array()
                    .unwrap()
                    .contains(&json!({"store": "job_log", "error": "WriteFailed", "jobs": 1}))
            );

            // A sync failure can leave the complete end record visible. A failed write
            // leaves no end record, so recovery cannot establish the exit result.
            let (_, restored) = load(&dir, 2).into_iter().next().unwrap();
            assert_eq!(restored.interrupted, interrupted);
            assert_eq!(restored.exit, if interrupted { None } else { Some(0) });
            crate::test_support::remove_own(&dir).unwrap();
        }
    }

    /// #16: a rewrite whose rename landed but whose directory sync failed has replaced the file.
    /// The writer must keep appending to the file now at the path, not to the unlinked old one,
    /// or the rest of the output and the end record never reach the log a restart reads.
    #[test]
    fn a_rewrite_that_fails_only_at_the_directory_sync_keeps_writing_to_the_file_on_disk() {
        let d = crate::test_support::root().join(format!("spool-p16d-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job {
            retain_secs: 3600,
            ..Job::default()
        };
        let mut w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        w.inject = fail_at(Step::DirSync);
        job.spool = Some(w);
        while job.spool.as_ref().unwrap().compactions() == 0 {
            job.push("stdout", "x".repeat(8 * 1024).as_bytes());
        }
        assert!(
            job.spool_failed,
            "a rewrite that is not confirmed durable is reported"
        );
        job.spool.as_mut().unwrap().inject = None;
        job.push("stdout", b"LAST-CHUNK-AFTER-REWRITE");
        let mut w = job.spool.take().unwrap();
        assert_eq!(w.compactions(), 1);
        job.finished_ms = Some(1);
        w.finish(&job).unwrap();
        let text = fs::read_to_string(file(&d, "j1")).unwrap();
        assert!(
            text.contains("LAST-CHUNK-AFTER-REWRITE"),
            "output written after the rewrite is missing from the log on disk"
        );
        assert!(
            text.lines()
                .last()
                .is_some_and(|l| l.contains("\"end\":true")),
            "the end record is missing from the log on disk"
        );
        let (_, back) = load(&d, 2).into_iter().next().unwrap();
        assert_eq!(
            back.kept, job.kept,
            "a restart reloads what the live job holds"
        );
        let _ = crate::test_support::remove_own(&d);
    }

    /// ARCH-F19-01: output that escapes to several times its size used to leave the compacted
    /// file over the cap, so every following read rewrote it (165 s for 20 MB). The number of
    /// rewrites now stays proportional to the output, no matter its content.
    #[test]
    fn control_heavy_output_rewrites_the_file_a_bounded_number_of_times() {
        let d = crate::test_support::root().join(format!("spool-f19a-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job {
            retain_secs: 3600,
            ..Job::default()
        };
        let w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        job.spool = Some(w);
        // 4 MiB of bytes that each escape to six: 24 MiB of JSON for a 2 MiB file cap.
        let read = "\u{1}\u{2}\u{3}\u{4}".repeat(2 * 1024);
        let reads = 4 * 1024 * 1024 / read.len();
        for _ in 0..reads {
            job.push("stdout", read.as_bytes());
        }
        let mut w = job.spool.take().unwrap();
        let rewrites = w.compactions();
        job.finished_ms = Some(1);
        w.finish(&job).unwrap();
        // About one rewrite per MiB of escaped output kept; the old behaviour was one per read.
        assert!(
            rewrites <= 40,
            "{rewrites} rewrites for {reads} reads of control-heavy output"
        );
        assert!(rewrites >= 1);
        let size = fs::metadata(file(&d, "j1")).unwrap().len();
        assert!(size <= MAX_FILE, "file {size} B is over the cap");
        // Nothing is silently lost: what a restart reloads plus what it counts as dropped is
        // everything that was written.
        let (_, back) = load(&d, 2).into_iter().next().expect("the spool reloads");
        assert_eq!(
            back.kept as u64 + back.dropped,
            (reads * read.len()) as u64,
            "reloaded + dropped must equal the output"
        );
        assert!(back.dropped > 0);
        let _ = crate::test_support::remove_own(&d);
    }

    /// Output that fits is never cut by a rewrite.
    #[test]
    fn plain_output_loses_nothing_to_a_rewrite() {
        let d = crate::test_support::root().join(format!("spool-f19b-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job {
            retain_secs: 3600,
            ..Job::default()
        };
        let w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        job.spool = Some(w);
        for _ in 0..640 {
            job.push("stdout", "x".repeat(8 * 1024).as_bytes());
        }
        let mut w = job.spool.take().unwrap();
        assert!(w.compactions() >= 1);
        job.finished_ms = Some(1);
        w.finish(&job).unwrap();
        let (_, back) = load(&d, 2).into_iter().next().unwrap();
        assert_eq!(back.kept, job.kept);
        assert_eq!(back.dropped, job.dropped);
        let _ = crate::test_support::remove_own(&d);
    }

    /// Ordinary text that only doubles when escaped (newlines) is kept whole across a restart.
    #[test]
    fn newline_heavy_output_reloads_what_the_live_job_holds() {
        let d = crate::test_support::root().join(format!("spool-f19n-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job {
            retain_secs: 3600,
            ..Job::default()
        };
        let w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        job.spool = Some(w);
        let read = "y\n".repeat(4 * 1024);
        for _ in 0..384 {
            job.push("stdout", read.as_bytes());
        }
        let mut w = job.spool.take().unwrap();
        job.finished_ms = Some(1);
        w.finish(&job).unwrap();
        let (_, back) = load(&d, 2).into_iter().next().unwrap();
        assert_eq!(back.kept, job.kept, "a restart lost output that fit");
        assert_eq!(back.dropped, job.dropped);
        let _ = crate::test_support::remove_own(&d);
    }

    /// When rewrites keep failing the file stops growing at twice the cap, the rest is counted as
    /// dropped, and the job log is not retried on every read.
    #[test]
    fn failing_rewrites_cannot_grow_the_file_without_bound() {
        let d = crate::test_support::root().join(format!("spool-f19f-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job {
            retain_secs: 3600,
            ..Job::default()
        };
        let mut w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        w.inject = fail_at(crate::private::Step::Create);
        job.spool = Some(w);
        let read = "\u{1}\u{2}\u{3}\u{4}".repeat(2 * 1024);
        for _ in 0..(8 * 1024 * 1024 / read.len()) {
            job.push("stdout", read.as_bytes());
        }
        let mut w = job.spool.take().unwrap();
        let tries = w.compactions();
        job.finished_ms = Some(1);
        w.finish(&job).unwrap();
        let size = fs::metadata(file(&d, "j1")).unwrap().len();
        assert!(size <= 2 * MAX_FILE + 4096, "file grew to {size} B");
        // One attempt per MAX_FILE / 4 of escaped output (about 48 MiB here), not one per read (512).
        assert!(tries <= 64, "{tries} rewrite attempts");
        // Nothing counted twice: what a restart reloads plus what it counts as dropped is the
        // output.
        let (_, back) = load(&d, 2).into_iter().next().unwrap();
        assert_eq!(
            back.kept as u64 + back.dropped,
            (8 * 1024 * 1024 / read.len() * read.len()) as u64
        );
        let _ = crate::test_support::remove_own(&d);
    }

    /// A disk that fails for a while and then recovers is used again, not given up on.
    #[test]
    fn spooling_resumes_when_rewrites_work_again() {
        let d = crate::test_support::root().join(format!("spool-f19r-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        let mut job = Job {
            retain_secs: 3600,
            ..Job::default()
        };
        let mut w = Writer::create(&d, "j1", header("j1", &job), vec![]).unwrap();
        w.inject = fail_at(crate::private::Step::Create);
        job.spool = Some(w);
        let read = "\u{1}\u{2}\u{3}\u{4}".repeat(2 * 1024);
        for _ in 0..(8 * 1024 * 1024 / read.len()) {
            job.push("stdout", read.as_bytes());
        }
        job.spool.as_mut().unwrap().inject = None;
        for _ in 0..(4 * 1024 * 1024 / read.len()) {
            job.push("stdout", read.as_bytes());
        }
        let mut w = job.spool.take().unwrap();
        job.finished_ms = Some(1);
        w.finish(&job).unwrap();
        let (_, back) = load(&d, 2).into_iter().next().unwrap();
        assert_eq!(
            back.chunks.back().map(|c| c.seq),
            job.chunks.back().map(|c| c.seq),
            "the newest output reached the file after the disk recovered"
        );
        let _ = crate::test_support::remove_own(&d);
    }
}
