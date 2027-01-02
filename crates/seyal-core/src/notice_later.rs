//! A one-time notice that may come back once. `notice.claim` with `later_days` records that it
//! was asked; once those days have passed it says "first" one more time, then never again.
//! `settle` ends it for good (an explicit answer). The record is one small file per notice in the
//! notices folder, so two windows of the same state cannot both be told "first".

use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::{Duration, SystemTime},
};

/// The most days a notice may wait before it is asked again.
pub(crate) const MAX_LATER_DAYS: u64 = 30;
/// A lock left behind by a crash is ignored after this long.
const STALE_LOCK: Duration = Duration::from_secs(60);
const DAY: u64 = 86_400;

/// What the file of a notice says.
#[derive(Debug, PartialEq, Eq)]
enum Record {
    /// Claimed the plain way, or settled: never again.
    Final,
    /// Asked this many times; the next time is due at `again_at` (unix seconds).
    Waiting { asks: u32, again_at: u64 },
}

fn parse(text: &str) -> Record {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    match (field("asks="), field("again_at=")) {
        (Some(asks), Some(again_at)) => Record::Waiting {
            asks: u32::try_from(asks).unwrap_or(u32::MAX),
            again_at,
        },
        _ => Record::Final,
    }
}

fn read(path: &Path) -> io::Result<Record> {
    use std::io::Read;
    let mut text = String::new();
    fs::File::open(path)?
        .take(256)
        .read_to_string(&mut text)
        .or_else(|e| {
            if e.kind() == io::ErrorKind::InvalidData {
                Ok(0)
            } else {
                Err(e)
            }
        })?;
    Ok(parse(&text))
}

/// Claims `name` in `dir` at `now` (unix seconds). Returns whether the caller is the one to ask.
/// `later_days` makes the notice come back once; without it the claim is the plain one-time kind.
pub(crate) fn claim(dir: &Path, name: &str, now: u64, later_days: Option<u64>) -> io::Result<bool> {
    let path = dir.join(name);
    let Some(days) = later_days else {
        return plain(&path);
    };
    let due = now.saturating_add(days.clamp(1, MAX_LATER_DAYS) * DAY);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            file.write_all(format!("asks=1\nagain_at={due}\n").as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => match read(&path)? {
            Record::Waiting { asks: 1, again_at } if is_due(again_at, now) => {
                second_ask(dir, name, now)
            }
            _ => Ok(false),
        },
        Err(e) => Err(e),
    }
}

/// Whether the second ask is due. A time further ahead than any wait allows (the clock was wrong
/// at the first ask) counts as due, so the question is not lost.
fn is_due(again_at: u64, now: u64) -> bool {
    again_at <= now || again_at > now.saturating_add((MAX_LATER_DAYS + 1) * DAY)
}

/// The plain claim: the first to create the file is first.
fn plain(path: &Path) -> io::Result<bool> {
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// The one repeat: whoever creates the lock file writes the final record and is first.
fn second_ask(dir: &Path, name: &str, now: u64) -> io::Result<bool> {
    let lock = dir.join(format!("{name}.lock"));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
    {
        Ok(_) => {
            // Read again under the lock: another window may have finished between our read and
            // our lock, and it must not be told "first" a second time.
            let still_due = matches!(
                read(&dir.join(name)),
                Ok(Record::Waiting { asks: 1, again_at }) if is_due(again_at, now)
            );
            let done = if still_due {
                fs::write(dir.join(name), "asks=2\n").map(|()| true)
            } else {
                Ok(false)
            };
            let _ = fs::remove_file(&lock);
            done
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let stale = fs::metadata(&lock)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age > STALE_LOCK);
            if stale {
                let _ = fs::remove_file(&lock);
            }
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// An explicit answer: the notice is never asked again.
pub(crate) fn settle(dir: &Path, name: &str) -> io::Result<()> {
    fs::write(dir.join(name), "settled\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "seyal-later-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_notice_that_waits_comes_back_once_after_its_days_and_then_never() {
        let dir = folder("once");
        assert!(claim(&dir, "n", 1_000, Some(3)).unwrap());
        assert!(
            !claim(&dir, "n", 1_000 + 2 * DAY, Some(3)).unwrap(),
            "not due yet"
        );
        assert!(
            claim(&dir, "n", 1_000 + 3 * DAY, Some(3)).unwrap(),
            "due: asked once more"
        );
        assert!(
            !claim(&dir, "n", 1_000 + 9 * DAY, Some(3)).unwrap(),
            "never a third time"
        );
        assert!(!claim(&dir, "n", 1_000 + 99 * DAY, Some(3)).unwrap());
    }

    #[test]
    fn a_settled_notice_is_never_asked_again_even_when_due() {
        let dir = folder("settle");
        assert!(claim(&dir, "n", 1_000, Some(3)).unwrap());
        settle(&dir, "n").unwrap();
        assert!(!claim(&dir, "n", 1_000 + 40 * DAY, Some(3)).unwrap());
    }

    #[test]
    fn only_one_of_two_windows_is_asked_when_it_comes_back() {
        let dir = folder("race");
        assert!(claim(&dir, "n", 0, Some(1)).unwrap());
        // A second window holds the lock: this one is not asked.
        fs::write(dir.join("n.lock"), "").unwrap();
        assert!(!claim(&dir, "n", 2 * DAY, Some(1)).unwrap());
        fs::write(dir.join("n.lock"), "").unwrap();
        // The other window finished: its lock is gone (simulated by a stale one).
        let old = SystemTime::now() - Duration::from_secs(600);
        fs::File::options()
            .write(true)
            .open(dir.join("n.lock"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(
            !claim(&dir, "n", 2 * DAY, Some(1)).unwrap(),
            "a stale lock is cleared, not taken"
        );
        assert!(claim(&dir, "n", 2 * DAY, Some(1)).unwrap());
        assert!(!claim(&dir, "n", 2 * DAY, Some(1)).unwrap());
        assert!(!dir.join("n.lock").exists());
    }

    #[test]
    fn a_plain_claim_and_an_old_empty_file_stay_final() {
        let dir = folder("plain");
        assert!(claim(&dir, "p", 0, None).unwrap());
        assert!(!claim(&dir, "p", 99 * DAY, None).unwrap());
        // A notice recorded by an older version is an empty file: it never comes back.
        assert!(!claim(&dir, "p", 99 * DAY, Some(1)).unwrap());
    }

    #[test]
    fn a_window_that_read_before_the_other_finished_is_not_told_first_twice() {
        let dir = folder("reread");
        assert!(claim(&dir, "n", 0, Some(1)).unwrap());
        assert!(second_ask(&dir, "n", 2 * DAY).unwrap());
        // It read the record earlier, then took the lock after the other was done.
        assert!(!second_ask(&dir, "n", 2 * DAY).unwrap());
        assert!(!dir.join("n.lock").exists());
    }

    #[test]
    fn a_second_ask_set_far_in_the_future_by_a_wrong_clock_is_still_asked() {
        let dir = folder("clock");
        assert!(claim(&dir, "n", 10 * 365 * DAY, Some(3)).unwrap());
        assert!(claim(&dir, "n", 1_000, Some(3)).unwrap());
    }

    #[test]
    fn the_days_are_bounded() {
        let dir = folder("bound");
        assert!(claim(&dir, "b", 0, Some(10_000)).unwrap());
        let text = fs::read_to_string(dir.join("b")).unwrap();
        assert_eq!(
            parse(&text),
            Record::Waiting {
                asks: 1,
                again_at: MAX_LATER_DAYS * DAY
            }
        );
    }
}
