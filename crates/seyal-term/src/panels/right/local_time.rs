//! The person's own clock and calendar day for a Unix time in milliseconds. Activity groups runs
//! by the local day they finished and the timeline shows the local time, so both need the zone.

/// A moment as the local clock reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Stamp {
    /// Whole local days since 1970-01-01, so yesterday is `day - 1` whatever the month.
    pub day: i64,
    pub hour: u32,
    pub minute: u32,
    /// 1 to 12 and 1 to 31, for a date that is neither today nor yesterday.
    pub month: u32,
    pub month_day: u32,
}

impl Stamp {
    /// `9:40`: the hour without a leading zero, the minute with one.
    pub(in crate::app) fn clock(self) -> String {
        format!("{}:{:02}", self.hour, self.minute)
    }

    /// `12 Mar`.
    pub(in crate::app) fn date(self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!(
            "{} {}",
            self.month_day,
            MONTHS[(self.month.clamp(1, 12) - 1) as usize]
        )
    }
}

/// `offset_secs` east of UTC applied to `unix_ms`. Split out so the calendar is tested without
/// depending on the zone of the machine that runs the tests.
pub(in crate::app) fn stamp_at(unix_ms: u64, offset_secs: i64) -> Stamp {
    let secs = (unix_ms / 1_000) as i64 + offset_secs;
    let day = secs.div_euclid(86_400);
    let in_day = secs.rem_euclid(86_400);
    // Civil date from the day count (Howard Hinnant's algorithm).
    let z = day + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month_day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    Stamp {
        day,
        hour: (in_day / 3_600) as u32,
        minute: (in_day % 3_600 / 60) as u32,
        month,
        month_day,
    }
}

/// The local zone's offset from UTC at `unix_ms`, in seconds; none when the zone cannot be read
/// (and on platforms without `localtime_r`). The one place the client asks the C library.
#[cfg(unix)]
pub(in crate::app) fn zone_offset(unix_ms: u64) -> Option<i64> {
    use std::mem::MaybeUninit;
    let at = libc::time_t::try_from(unix_ms / 1_000).ok()?;
    let mut local = MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `localtime_r` reads the time_t we pass and writes only into the `tm` we pass, and
    // unlike `localtime` keeps no shared static buffer. `tm` is read only after it reports
    // success (a non-null result), when every field has been initialised.
    unsafe {
        if libc::localtime_r(&at, local.as_mut_ptr()).is_null() {
            return None;
        }
        // `tm_gmtoff` is a `long`: already 64 bits here, narrower on some targets.
        #[allow(clippy::useless_conversion)]
        Some(i64::from(local.assume_init().tm_gmtoff))
    }
}

#[cfg(not(unix))]
pub(in crate::app) fn zone_offset(_unix_ms: u64) -> Option<i64> {
    None
}

/// `unix_ms` on the local clock (UTC when the zone cannot be read).
pub(in crate::app) fn local(unix_ms: u64) -> Stamp {
    stamp_at(unix_ms, zone_offset(unix_ms).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_reads_the_clock_and_the_date_in_the_given_zone() {
        // 2027-01-01 09:40:00 UTC.
        let ms = 1_798_796_400_000;
        let utc = stamp_at(ms, 0);
        assert_eq!((utc.hour, utc.minute), (9, 40));
        assert_eq!(utc.clock(), "9:40");
        assert_eq!(utc.date(), "1 Jan");
        // Five and a half hours east is the same day at 15:10; eleven hours west is the day before.
        assert_eq!(stamp_at(ms, 19_800).clock(), "15:10");
        let west = stamp_at(ms, -11 * 3_600);
        assert_eq!(west.day, utc.day - 1);
        assert_eq!(west.date(), "31 Dec");
        assert_eq!(west.clock(), "22:40");
    }

    #[test]
    fn leap_days_and_month_ends_count_as_single_days() {
        let feb29 = stamp_at(1_709_210_400_000, 0); // 2024-02-29 12:40 UTC
        assert_eq!(feb29.date(), "29 Feb");
        let next = stamp_at(1_709_210_400_000 + 86_400_000, 0);
        assert_eq!((next.date(), next.day - feb29.day), ("1 Mar".to_owned(), 1));
    }
}

#[cfg(all(test, unix))]
mod zone_tests {
    use super::*;

    #[test]
    fn the_zone_offset_is_a_plausible_number_of_seconds() {
        let offset = zone_offset(1_798_804_800_000).expect("the test machine has a zone");
        assert!((-14 * 3_600..=14 * 3_600).contains(&offset), "{offset}");
    }
}
