//! One measured trial, and the calibration trial that uses the same procedure: start a capture
//! of the window, take a quiet baseline frame, run the stimulus at a recorded host time, find
//! the first frame in which the watched region changed, restore the screen, stop the capture.

use std::{io, time::Duration};

use objc2::rc::Retained;
use objc2_screen_capture_kit::SCWindow;

use crate::{
    diff::{self, Rect},
    mac::{
        capture::{Capture, OwnedFrame, Shared, Watch},
        now_ns,
    },
    result::Trial,
};

/// Detection parameters shared by every trial of a run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    /// Per-pixel colour difference (sum over B, G, R) that counts as changed.
    pub(crate) pixel_threshold: u16,
    /// Changed pixels in the region that make a frame "shows the glyph".
    pub(crate) min_changed: usize,
    pub(crate) baseline_timeout: Duration,
    pub(crate) change_timeout: Duration,
}

pub(crate) const SETTINGS: Settings = Settings {
    pixel_threshold: 48,
    min_changed: 12,
    baseline_timeout: Duration::from_secs(3),
    change_timeout: Duration::from_millis(700),
};

const POLL: Duration = Duration::from_millis(2);
/// Frames sampled to find the output load pane's moving pixels.
pub(crate) const MOVING_FRAMES: usize = 6;
const QUIET: Duration = Duration::from_millis(80);

/// What a trial reports besides the latency.
pub(crate) struct Outcome {
    pub(crate) trial: Trial,
    /// Whether the screen returned to its baseline after `restore`.
    pub(crate) restored: bool,
}

/// How the trial waits (a plain sleep for Seyal, a window-event loop for the calibration window).
pub(crate) type Wait<'a> = &'a mut dyn FnMut(Duration);

fn invalid(reason: &str, restored: bool) -> Outcome {
    Outcome {
        trial: Trial::Invalid {
            reason: reason.to_string(),
        },
        restored,
    }
}

/// Runs one trial. `stimulus` is the action being timed (a posted key, a colour flip);
/// `restore` puts the screen back for the next trial.
pub(crate) fn measure_once(
    window: &Retained<SCWindow>,
    watch: Watch,
    stimulus: &mut dyn FnMut() -> io::Result<()>,
    restore: &mut dyn FnMut() -> io::Result<()>,
    wait: Wait,
    s: &Settings,
) -> io::Result<Outcome> {
    let shared = Shared::default();
    shared.watch(watch, s.pixel_threshold);
    let capture = Capture::start(window, &shared)?;
    let outcome = run_started(&shared, stimulus, restore, wait, s);
    let stopped = capture.stop();
    let outcome = outcome?;
    stopped?;
    Ok(outcome)
}

fn run_started(
    shared: &Shared,
    stimulus: &mut dyn FnMut() -> io::Result<()>,
    restore: &mut dyn FnMut() -> io::Result<()>,
    wait: Wait,
    s: &Settings,
) -> io::Result<Outcome> {
    let mut waited = Duration::ZERO;
    while !shared.rebase() {
        if waited >= s.baseline_timeout {
            return Ok(invalid("no baseline frame arrived from the capture", true));
        }
        wait(POLL);
        waited += POLL;
    }
    wait(QUIET);
    if diff::changed_before(&shared.samples(), u64::MAX, s.min_changed) {
        return Ok(invalid(
            "the region was not quiet before the stimulus",
            true,
        ));
    }
    shared.rebase();
    let t_post = now_ns();
    stimulus()?;
    let mut waited = Duration::ZERO;
    let found = loop {
        let samples = shared.samples();
        if let Some(sample) = diff::first_visible(&samples, t_post, s.min_changed) {
            break Some(*sample);
        }
        if waited >= s.change_timeout {
            break None;
        }
        wait(POLL);
        waited += POLL;
    };
    let before_post = diff::changed_before(&shared.samples(), t_post, s.min_changed);
    restore()?;
    let restored = settled(shared, wait, s);
    let trial = match found {
        None => Trial::Censored {
            min_ms: s.change_timeout.as_millis() as f64,
        },
        Some(_) if before_post => Trial::Invalid {
            reason: "a frame changed before the stimulus was posted".to_string(),
        },
        Some(sample) => Trial::Valid {
            raw_ms: sample.pts_ns.saturating_sub(t_post) as f64 / 1e6,
        },
    };
    Ok(Outcome { trial, restored })
}

/// Waits until the newest frame matches the baseline again (true) or the timeout (false).
fn settled(shared: &Shared, wait: Wait, s: &Settings) -> bool {
    let mut waited = Duration::ZERO;
    loop {
        if shared
            .samples()
            .last()
            .is_some_and(|last| last.changed < s.min_changed)
        {
            return true;
        }
        if waited >= s.change_timeout {
            return false;
        }
        wait(POLL);
        waited += POLL;
    }
}

/// What changes across a series of frames while nothing is typed (every consecutive pair, so slow
/// columns show too): where something keeps moving (the output-load pane), as per-column counts
/// and a hull, in frame pixels. At least `MOVING_FRAMES` frames must arrive.
pub(crate) fn moving_bounds(
    window: &Retained<SCWindow>,
    wait: Wait,
    s: &Settings,
    span: Duration,
) -> io::Result<diff::Movement> {
    let shared = Shared::default();
    shared.watch(Watch::Off, s.pixel_threshold);
    shared.keep_full_frames(true);
    let capture = Capture::start(window, &shared)?;
    let result = (|| {
        let mut waited = Duration::ZERO;
        while shared.latest_full().is_none() {
            if waited >= s.baseline_timeout {
                return Err(io::Error::other("no frame arrived from the capture"));
            }
            wait(POLL);
            waited += POLL;
        }
        let step = span / MOVING_FRAMES as u32;
        let mut frames: Vec<OwnedFrame> = shared.latest_full().into_iter().collect();
        let mut seen = shared.frames_seen();
        // A frame counts only if the window really drew a new one since the last.
        for _ in 0..MOVING_FRAMES * 3 {
            if frames.len() >= MOVING_FRAMES {
                break;
            }
            wait(step);
            if shared.frames_seen() != seen {
                seen = shared.frames_seen();
                frames.extend(shared.latest_full());
            }
        }
        if frames.len() < MOVING_FRAMES {
            return Err(io::Error::other(
                "too few frames arrived while looking for the output load",
            ));
        }
        let views: Vec<_> = frames.iter().map(|f| f.view()).collect();
        diff::movement(&views, s.pixel_threshold).ok_or_else(|| {
            io::Error::other("the captured frames cannot be compared (they differ in size, or a frame is unusable); the window may have changed size")
        })
    })();
    let stopped = capture.stop();
    let found = result?;
    stopped?;
    Ok(found)
}

/// Finds the rectangle where one typed key changes the window: the bounding box of the pixels
/// that differ between the frame before and the frame after `stimulus`, grown by `margin`. With
/// `within` (the area and the exact frame size of the look it was measured in), only pixels inside that area are compared (the rest of the window, for example a
/// pane that keeps scrolling, is ignored), and the grown rectangle must stay inside it.
pub(crate) fn probe_region(
    window: &Retained<SCWindow>,
    stimulus: &mut dyn FnMut() -> io::Result<()>,
    restore: &mut dyn FnMut() -> io::Result<()>,
    wait: Wait,
    s: &Settings,
    margin: usize,
    within: Option<(&Rect, (usize, usize))>,
) -> io::Result<Rect> {
    let shared = Shared::default();
    shared.watch(Watch::Off, s.pixel_threshold);
    shared.keep_full_frames(true);
    let capture = Capture::start(window, &shared)?;
    let result = (|| {
        let mut waited = Duration::ZERO;
        while shared.latest_full().is_none() {
            if waited >= s.baseline_timeout {
                return Err(io::Error::other("no frame arrived from the capture"));
            }
            wait(POLL);
            waited += POLL;
        }
        wait(QUIET);
        let before = shared
            .latest_full()
            .ok_or_else(|| io::Error::other("no baseline frame"))?;
        let seen = shared.frames_seen();
        stimulus()?;
        let mut waited = Duration::ZERO;
        while shared.frames_seen() == seen && waited < s.change_timeout {
            wait(POLL);
            waited += POLL;
        }
        wait(QUIET * 2);
        let after = shared
            .latest_full()
            .ok_or_else(|| io::Error::other("no frame after the probe key"))?;
        restore()?;
        wait(QUIET * 2);
        let sizes = ((before.width, before.height), (after.width, after.height));
        if let Some(why) =
            within.and_then(|(_, look)| diff::probe_size_refusal(look, sizes.0, sizes.1))
        {
            return Err(io::Error::other(why));
        }
        if sizes.0 != sizes.1
            || within.is_some_and(|(area, _)| !area.fits(before.width, before.height))
        {
            return Err(io::Error::other(
                "the window changed size during the probe; run again without touching the window",
            ));
        }
        let within = within.map(|(area, _)| area);
        let bounds = diff::change_bounds_in(
            &before.view(),
            &after.view(),
            s.pixel_threshold,
            within,
        )
        .ok_or_else(|| {
            io::Error::other(
                "the probe key changed nothing on screen; the window may not be receiving input",
            )
        })?;
        let grown = bounds.grown(margin, before.width, before.height);
        match within {
            Some(area) if !area.contains(&grown) => Err(io::Error::other(format!(
                "the typed glyph's region ({}x{} at {},{}) is not wholly inside the typing pane's area ({}x{} at {},{}); the run is refused",
                grown.w, grown.h, grown.x, grown.y, area.w, area.h, area.x, area.y
            ))),
            _ => Ok(grown),
        }
    })();
    let stopped = capture.stop();
    let rect = result?;
    stopped?;
    Ok(rect)
}
