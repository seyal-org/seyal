//! Platform glue: the only code in the helper that touches the OS (permission state, key
//! posting, window capture, the host clock). Everything it returns is plain data, so the
//! measurement logic around it stays testable without a display.

pub(super) mod calibration;
pub(super) mod capture;
pub(super) mod input;
pub(super) mod permissions;

use objc2_core_media::CMClock;

/// The host clock in nanoseconds: the time base of ScreenCaptureKit frame timestamps, so a key
/// post time and a frame time are directly comparable.
pub(super) fn now_ns() -> u64 {
    // SAFETY: the host time clock is a process-wide singleton that CoreMedia always provides;
    // `host_time_clock` and `time` have no preconditions beyond a valid clock reference.
    let time = unsafe { CMClock::host_time_clock().time() };
    cm_time_ns(time.value, time.timescale)
}

/// Converts a CoreMedia `value / timescale` seconds pair to nanoseconds (0 for a bad timescale).
pub(super) fn cm_time_ns(value: i64, timescale: i32) -> u64 {
    if timescale <= 0 || value < 0 {
        return 0;
    }
    (i128::from(value) * 1_000_000_000 / i128::from(timescale)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_media_times_convert_to_nanoseconds() {
        assert_eq!(cm_time_ns(1, 1), 1_000_000_000);
        assert_eq!(cm_time_ns(5_000_000, 1_000_000_000), 5_000_000);
        assert_eq!(cm_time_ns(1, 240), 4_166_666);
        assert_eq!(cm_time_ns(-1, 240), 0);
        assert_eq!(cm_time_ns(1, 0), 0);
    }
}
