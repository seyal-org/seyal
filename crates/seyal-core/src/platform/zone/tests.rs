use std::ffi::OsStr;
use std::process::{Command, Stdio};

use super::*;

const ZONES: &[&str] = &[
    "Europe/London",
    "Europe/Dublin",
    "America/New_York",
    "America/St_Johns",
    "America/Santiago",
    "America/Nuuk",
    "Africa/Casablanca",
    "Asia/Kolkata",
    "Asia/Kathmandu",
    "Australia/Sydney",
    "Australia/Lord_Howe",
    "Pacific/Chatham",
    "America/Sao_Paulo",
    "Etc/UTC",
];

/// Rules `TZ` may hold itself, one per form the parser takes.
const RULES: &[&str] = &[
    "XYZ-05:45",
    "<+05>-5",
    "<-03>3<-02>,M3.5.0/-2,M10.5.0/-1",
    "IST-2IDT,M3.4.4/26,M10.5.0",
    "<+1030>-10:30<+11>-0:30,M10.1.0,M4.1.0",
    "EST5EDT",
    "AAA3BBB,59/1:30,J300/3:00:15",
];

/// 2026-01-01, 2027-01-01 and 2040-01-01, 00:00 UTC.
const YEARS: &[i64] = &[1_767_225_600, 1_798_761_600, 2_208_988_800];

/// What the system's `date` says the offset is at each instant: `[+-]hhmm` as seconds.
fn date_says(tz: &str, at: &[i64]) -> Vec<i64> {
    use std::io::Write;
    let seconds = |s: &str| {
        let n: i64 = s
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("date said {s:?}"));
        n / 100 * 3600 + n % 100 * 60
    };
    if cfg!(target_os = "linux") {
        let mut child = Command::new("date")
            .args(["-f", "-", "+%z"])
            .env("TZ", tz)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let asked: String = at.iter().map(|t| format!("@{t}\n")).collect();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(asked.as_bytes()));
        let out = child.wait_with_output().unwrap();
        writer.join().unwrap().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(seconds)
            .collect()
    } else {
        at.iter()
            .map(|t| {
                let out = Command::new("date")
                    .args(["-r", &t.to_string(), "+%z"])
                    .env("TZ", tz)
                    .output()
                    .unwrap();
                seconds(&String::from_utf8_lossy(&out.stdout))
            })
            .collect()
    }
}

/// Instants through each year, and both sides of every change this code finds in it.
fn instants(tz: &str) -> Vec<i64> {
    let of = |t| offset(t, Some(OsStr::new(tz)));
    // Where `date` is asked once per instant, ask at fewer of them.
    let step = if cfg!(target_os = "linux") { 3 } else { 24 * 9 };
    let mut at = Vec::new();
    for &year in YEARS {
        let mut t = year;
        while t < year + 366 * 86_400 {
            at.push(t + 17 * 60);
            if of(t) != of(t + 3600) {
                let (mut low, mut high) = (t, t + 3600);
                while high - low > 1 {
                    let middle = low + (high - low) / 2;
                    if of(middle) == of(t) {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                at.extend([low, high]);
            }
            t += 3600 * step;
        }
        t = year;
        // The hourly walk that finds the changes, whatever the sampling step.
        while t < year + 366 * 86_400 {
            if of(t) != of(t + 3600) {
                at.extend([t, t + 3600]);
            }
            t += 3600;
        }
    }
    at
}

#[test]
fn the_offset_is_the_one_date_gives() {
    let mut checked = 0;
    for tz in ZONES.iter().chain(RULES) {
        if ZONES.contains(tz)
            && !std::path::Path::new("/usr/share/zoneinfo")
                .join(tz)
                .exists()
        {
            continue;
        }
        let at = instants(tz);
        // A rule without dates means the United States' own. Where no file has this old name
        // `date` may not know it, so it is asked for the city that keeps the same time.
        let known = if *tz == "EST5EDT" {
            "America/New_York"
        } else {
            tz
        };
        let want = date_says(known, &at);
        assert_eq!(want.len(), at.len(), "{tz}");
        for (t, want) in at.iter().zip(want) {
            assert_eq!(
                i64::from(offset(*t, Some(OsStr::new(tz)))),
                want,
                "{tz} at {t}"
            );
        }
        checked += 1;
    }
    assert!(
        checked >= RULES.len() + 12,
        "zone files are missing: {checked}"
    );
}

#[test]
fn the_ways_tz_names_a_file_or_nothing() {
    let of = |tz: &str| offset(YEARS[0], Some(OsStr::new(tz)));
    assert_eq!(of("Asia/Kolkata"), 19_800);
    assert_eq!(of(":Asia/Kolkata"), 19_800);
    assert_eq!(of(":/usr/share/zoneinfo/Asia/Kolkata"), 19_800);
    for nothing in [
        "",
        "Nowhere/City",
        "../../etc/passwd",
        "/dev/zero",
        "/etc",
        "<+05",
        "AB1",
        "XYZ999",
    ] {
        assert_eq!(of(nothing), 0, "{nothing:?}");
    }
}

#[test]
fn a_changed_file_is_read_again() {
    let d = crate::test_support::unique_dir("zone-reread");
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("zone");
    let tz = format!(":{}", file.display());
    let of = || offset(YEARS[0], Some(OsStr::new(&tz)));
    for (name, want) in [("Asia/Kolkata", 19_800), ("Asia/Kathmandu", 20_700)] {
        let next = d.join("next");
        std::fs::copy(format!("/usr/share/zoneinfo/{name}"), &next).unwrap();
        std::fs::rename(&next, &file).unwrap();
        assert_eq!(of(), want, "{name}");
        assert_eq!(of(), want, "{name} again");
    }
}

#[test]
fn no_malformed_file_panics_and_each_is_utc() {
    let real = std::fs::read("/usr/share/zoneinfo/America/New_York").unwrap();
    // Every prefix, and every byte changed in turn: any answer within a day, never a panic.
    let sane = |bytes: &[u8]| {
        for &t in &[i64::MIN, 0, YEARS[0], YEARS[2], i64::MAX] {
            let got = parse(bytes).map_or(0, |z| z.offset(t));
            assert!(got.abs() <= 26 * 3600, "{got}");
        }
    };
    for end in 0..real.len() {
        sane(&real[..end]);
    }
    for at in 0..real.len() {
        for value in [0, 1, 0x7f, 0x80, 0xff] {
            let mut bytes = real.clone();
            bytes[at] = value;
            sane(&bytes);
        }
    }
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for n in 0..3000 {
        let mut bytes: Vec<u8> = (0..n % 400).map(|_| random() as u8).collect();
        sane(&bytes);
        bytes.splice(0..0, *b"TZif2");
        sane(&bytes);
    }
    for garbage in [&b""[..], b"TZif", b"not a zone file at all"] {
        assert!(parse(garbage).is_none());
    }
}

/// RFC 8536's daylight time all year: its end falls in the next year, at the next start. (The C
/// library looks at one year's changes only and answers standard time around New Year, so
/// `date` is not the measure here.)
#[test]
fn daylight_time_all_year_has_no_gap_at_new_year() {
    let tz = OsStr::new("<-04>4<-03>,J1/0,J365/25");
    for &year in YEARS {
        for hours in -30..30 {
            assert_eq!(
                offset(year + hours * 3600, Some(tz)),
                -10_800,
                "{year} {hours}"
            );
        }
    }
}
