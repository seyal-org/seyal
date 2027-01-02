//! The person's time zone, read in this process from the system's zone files (TZif, RFC 8536)
//! or from a POSIX `TZ` rule: no program is started and nothing is waited for. A zone that cannot
//! be read or does not parse is UTC.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::sync::LockExt;

/// The most of a zone file read; real ones are a few kilobytes.
const MAX_FILE: u64 = 256 * 1024;
/// The longest offset from UTC taken as real.
const MAX_OFFSET: i64 = 26 * 3600;
/// Instants outside this are taken as its ends, so that calendar sums cannot overflow.
const MAX_INSTANT: i64 = 1 << 44;
const DAY: i64 = 86_400;
/// Where a zone's name is looked up, after `TZDIR`.
const DIRS: &[&str] = &[
    "/usr/share/zoneinfo",
    "/usr/lib/zoneinfo",
    "/usr/share/lib/zoneinfo",
    "/var/db/timezone/zoneinfo",
    "/etc/zoneinfo",
];
const SYSTEM_ZONE: &str = "/etc/localtime";

/// This machine's clock at `at` (Unix seconds) as `HH:MM`.
pub fn local_hhmm(at: i64) -> String {
    let tz = std::env::var_os("TZ");
    let local = at.saturating_add(i64::from(offset(at, tz.as_deref())));
    let second = local.rem_euclid(DAY);
    format!("{:02}:{:02}", second / 3600, second / 60 % 60)
}

/// Seconds east of UTC at `at` in the zone `tz` says (`TZ`'s value; `None` when it is not set).
pub fn offset(at: i64, tz: Option<&OsStr>) -> i32 {
    zone(tz).map_or(0, |z| z.offset(at))
}

/// The same, or `None` when the zone is not known: for a time that a person is promised, where
/// UTC would be a wrong answer. An empty `TZ` says UTC itself.
pub fn known_offset(at: i64, tz: Option<&OsStr>) -> Option<i32> {
    if tz.is_some_and(|tz| tz.is_empty() || tz == ":") {
        return Some(0);
    }
    zone(tz).map(|z| z.offset(at))
}

/// What says the file is still the one that was read.
#[derive(Clone, PartialEq, Eq)]
struct Identity {
    path: PathBuf,
    file: (u64, u64),
    changed: (i64, i64),
    len: u64,
}

static LAST: Mutex<Option<(Identity, Option<Arc<Zone>>)>> = Mutex::new(None);

fn zone(tz: Option<&OsStr>) -> Option<Arc<Zone>> {
    let Some(tz) = tz else {
        return read(Path::new(SYSTEM_ZONE));
    };
    let tz: OsString = tz.to_owned();
    let text = tz.to_str()?;
    let name = text.strip_prefix(':').unwrap_or(text);
    if name.is_empty() {
        return None;
    }
    if let Some(path) = named(name) {
        return read(&path);
    }
    // No such file: the value may be a rule itself.
    Rule::parse(text.as_bytes()).map(|rule| {
        Arc::new(Zone {
            rule: Some(rule),
            ..Zone::default()
        })
    })
}

/// The file a zone name means, when there is one.
fn named(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.is_absolute() {
        return path.exists().then(|| path.to_path_buf());
    }
    // A name stays inside the zone folders.
    if path
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    std::env::var_os("TZDIR")
        .map(PathBuf::from)
        .into_iter()
        .chain(DIRS.iter().map(PathBuf::from))
        .map(|dir| dir.join(path))
        .find(|p| p.is_file())
}

/// The zone in `path`, parsed again only when the file is another or has changed.
fn read(path: &Path) -> Option<Arc<Zone>> {
    let meta = std::fs::metadata(path).ok()?;
    // Only a regular file is opened: a device or a pipe could keep a read waiting.
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let identity = Identity {
        path: path.to_path_buf(),
        file: (meta.dev(), meta.ino()),
        changed: (meta.mtime(), meta.mtime_nsec()),
        len: meta.len(),
    };
    if let Some((known, zone)) = LAST.locked().as_ref()
        && *known == identity
    {
        return zone.clone();
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE)
        .read_to_end(&mut bytes)
        .ok()?;
    let zone = parse(&bytes).map(Arc::new);
    *LAST.locked() = Some((identity, zone.clone()));
    zone
}

/// One zone: the changes listed in its file, and the rule for after them.
#[derive(Default)]
struct Zone {
    /// Instants of change, ascending, each with the offset that begins there.
    changes: Vec<(i64, i32)>,
    /// The offset before the first change.
    first: i32,
    rule: Option<Rule>,
}

impl Zone {
    fn offset(&self, at: i64) -> i32 {
        let at = at.clamp(-MAX_INSTANT, MAX_INSTANT);
        let past = self.changes.partition_point(|&(from, _)| from <= at);
        if past == self.changes.len()
            && let Some(rule) = &self.rule
        {
            return rule.offset(at);
        }
        match past.checked_sub(1) {
            Some(i) => self.changes[i].1,
            None => self.first,
        }
    }
}

/// The counts of one TZif header, and the size of the data they describe.
struct Header {
    version: u8,
    times: usize,
    types: usize,
    data: usize,
}

fn header(bytes: &[u8], time_size: usize) -> Option<Header> {
    let head = bytes.get(..44)?;
    if &head[..4] != b"TZif" {
        return None;
    }
    let count = |i: usize| -> Option<usize> {
        let at = 20 + 4 * i;
        let n = u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?);
        // No count of a real file comes near this; it keeps the sums small.
        (u64::from(n) <= MAX_FILE).then_some(n as usize)
    };
    let [ut, std, leap, times, types, chars] = [
        count(0)?,
        count(1)?,
        count(2)?,
        count(3)?,
        count(4)?,
        count(5)?,
    ];
    Some(Header {
        version: head[4],
        times,
        types,
        data: times * (time_size + 1) + types * 6 + chars + leap * (time_size + 4) + std + ut,
    })
}

fn parse(bytes: &[u8]) -> Option<Zone> {
    let old = header(bytes, 4)?;
    // Version 2 and later repeat the data with 8-byte times, and end in a rule.
    let (head, start, size) = if old.version == 0 {
        (old, 44, 4)
    } else {
        let second = 44 + old.data;
        (header(bytes.get(second..)?, 8)?, second + 44, 8)
    };
    let data = bytes.get(start..start.checked_add(head.data)?)?;
    let times = data.get(..head.times * size)?;
    let indexes = data.get(head.times * size..head.times * (size + 1))?;
    let types = data.get(head.times * (size + 1)..head.times * (size + 1) + head.types * 6)?;
    let offsets: Vec<i32> = types
        .as_chunks::<6>()
        .0
        .iter()
        .map(|t| {
            let offset = i32::from_be_bytes([t[0], t[1], t[2], t[3]]);
            (i64::from(offset).abs() <= MAX_OFFSET).then_some(offset)
        })
        .collect::<Option<_>>()?;
    let first = *offsets.first()?;
    let mut changes = Vec::with_capacity(head.times);
    for (time, &index) in times.chunks_exact(size).zip(indexes) {
        let time = match size {
            4 => i64::from(i32::from_be_bytes(time.try_into().ok()?)),
            _ => i64::from_be_bytes(time.try_into().ok()?),
        };
        if changes.last().is_some_and(|&(last, _)| last >= time) {
            return None;
        }
        changes.push((time, *offsets.get(usize::from(index))?));
    }
    let rule = match size {
        8 => {
            let footer = bytes.get(start + head.data..)?.strip_prefix(b"\n")?;
            let end = footer.iter().position(|&b| b == b'\n')?;
            match &footer[..end] {
                [] => None,
                text => Some(Rule::parse(text)?),
            }
        }
        _ => None,
    };
    Some(Zone {
        changes,
        first,
        rule,
    })
}

/// The day of the year a rule names.
#[derive(Clone, Copy)]
enum Day {
    /// `Jn`: 1 to 365, 29 February never counted.
    Julian(i64),
    /// `n`: 0 to 365, 29 February counted.
    Ordinal(i64),
    /// `Mm.w.d`: weekday `d` of week `w` (5: the last) of month `m`.
    Weekday { month: i64, week: i64, day: i64 },
}

/// A yearly change: the day, and the local time of it in seconds (it may pass the day's ends).
#[derive(Clone, Copy)]
struct Change {
    day: Day,
    time: i64,
}

/// A POSIX `TZ` rule: `std offset[dst[offset][,start[/time],end[/time]]]`. Offsets are kept
/// east of UTC, the other way round from how they are written.
struct Rule {
    standard: i64,
    daylight: Option<(i64, Change, Change)>,
}

impl Rule {
    fn parse(text: &[u8]) -> Option<Rule> {
        let mut p = Cursor(text);
        p.name()?;
        let standard = -p.seconds(24)?;
        if p.0.is_empty() {
            return Some(Rule {
                standard,
                daylight: None,
            });
        }
        p.name()?;
        let ahead = match p.0.first() {
            None | Some(b',') => standard + 3600,
            _ => -p.seconds(24)?,
        };
        let (start, end) = if p.0.is_empty() {
            // Without dates the C library takes these.
            let at = |month, week| Change {
                day: Day::Weekday {
                    month,
                    week,
                    day: 0,
                },
                time: 7200,
            };
            (at(3, 2), at(11, 1))
        } else {
            p.eat(b',')?;
            let start = p.change()?;
            p.eat(b',')?;
            (start, p.change()?)
        };
        p.0.is_empty().then_some(Rule {
            standard,
            daylight: Some((ahead, start, end)),
        })
    }

    fn offset(&self, at: i64) -> i32 {
        let east = |seconds: i64| i32::try_from(seconds).unwrap_or(0);
        let Some((ahead, start, end)) = self.daylight else {
            return east(self.standard);
        };
        let year = year_of((at + self.standard).div_euclid(DAY));
        let mut now = None;
        // The changes around this year: the last one passed says which time it is. A change
        // may fall in the year next to the one it is named for.
        for year in year - 1..=year + 1 {
            let begins = start.local(year) - self.standard;
            let ends = end.local(year) - ahead;
            for change in [(begins, true), (ends, false)] {
                // At one instant (daylight time all year) the start counts.
                if change.0 <= at && now.is_none_or(|last| change > last) {
                    now = Some(change);
                }
            }
        }
        // Before all of them: the other side of the earliest.
        let summer = now.map_or_else(
            || end.local(year - 1) - ahead < start.local(year - 1) - self.standard,
            |(_, begun)| begun,
        );
        east(if summer { ahead } else { self.standard })
    }
}

impl Change {
    /// The local instant of the change in `year`.
    fn local(self, year: i64) -> i64 {
        let new_year = days_from_civil(year, 1, 1);
        let leap = days_from_civil(year + 1, 1, 1) - new_year == 366;
        let day = match self.day {
            Day::Julian(n) => new_year + n - 1 + i64::from(leap && n >= 60),
            Day::Ordinal(n) => new_year + n,
            Day::Weekday { month, week, day } => {
                let first = days_from_civil(year, month, 1);
                let next = match month {
                    12 => days_from_civil(year + 1, 1, 1),
                    _ => days_from_civil(year, month + 1, 1),
                };
                // 1 January 1970 was a Thursday.
                let weekday = (first + 4).rem_euclid(7);
                let mut found = first + (day - weekday).rem_euclid(7) + 7 * (week - 1);
                while found >= next {
                    found -= 7;
                }
                found
            }
        };
        day * DAY + self.time
    }
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The calendar year of a day counted from 1970-01-01.
fn year_of(days: i64) -> i64 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    // The count above runs from 1 March: its last two months are of the next year.
    year + era * 400 + i64::from(of_year >= 306)
}

/// What is left of a rule's text.
struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn eat(&mut self, byte: u8) -> Option<()> {
        self.0 = self.0.strip_prefix(&[byte])?;
        Some(())
    }

    /// A zone's short name: letters, or `<...>` holding digits and signs too.
    fn name(&mut self) -> Option<()> {
        if self.eat(b'<').is_some() {
            let end = self.0.iter().position(|&b| b == b'>')?;
            let ok = self.0[..end]
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-');
            (ok && end >= 1).then_some(())?;
            self.0 = &self.0[end + 1..];
        } else {
            let end = self
                .0
                .iter()
                .take_while(|b| b.is_ascii_alphabetic())
                .count();
            (end >= 3).then_some(())?;
            self.0 = &self.0[end..];
        }
        Some(())
    }

    fn number(&mut self, most: i64) -> Option<i64> {
        let digits = self.0.iter().take_while(|b| b.is_ascii_digit()).count();
        (1..=3).contains(&digits).then_some(())?;
        let value = self.0[..digits]
            .iter()
            .fold(0, |n, b| n * 10 + i64::from(b - b'0'));
        self.0 = &self.0[digits..];
        (value <= most).then_some(value)
    }

    /// `[+|-]hh[:mm[:ss]]` in seconds.
    fn seconds(&mut self, most_hours: i64) -> Option<i64> {
        let sign = if self.eat(b'-').is_some() {
            -1
        } else {
            let _ = self.eat(b'+');
            1
        };
        let mut total = self.number(most_hours)? * 3600;
        for unit in [60, 1] {
            if self.eat(b':').is_none() {
                break;
            }
            total += self.number(59)? * unit;
        }
        Some(sign * total)
    }

    /// `date[/time]`; the time is 02:00 when none is written.
    fn change(&mut self) -> Option<Change> {
        let day = if self.eat(b'J').is_some() {
            Day::Julian(self.number(365).filter(|&n| n >= 1)?)
        } else if self.eat(b'M').is_some() {
            let month = self.number(12).filter(|&n| n >= 1)?;
            self.eat(b'.')?;
            let week = self.number(5).filter(|&n| n >= 1)?;
            self.eat(b'.')?;
            let day = self.number(6)?;
            Day::Weekday { month, week, day }
        } else {
            Day::Ordinal(self.number(365)?)
        };
        let time = match self.eat(b'/') {
            // RFC 8536 lets the hours run a week either way.
            Some(()) => self.seconds(167)?,
            None => 7200,
        };
        Some(Change { day, time })
    }
}

#[cfg(test)]
mod tests;
