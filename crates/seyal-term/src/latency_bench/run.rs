//! `check` and `run`: the orchestration of one benchmark, from permission state to result file.

use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};

use objc2_core_graphics::{CGDisplayCopyDisplayMode, CGDisplayMode, CGMainDisplayID};
use serde_json::{Value, json};

use crate::{
    cli::RunArgs,
    diff::{self, Rect},
    mac::{
        calibration::{self, Flipper},
        capture::{self, Shared, Watch},
        input::tap,
        permissions,
    },
    machine,
    plan::{self, BACKSPACE_KEYCODE, TRIAL_CHAR, VERIFY_SEQUENCE},
    proof,
    result::{self, Calibration, Context, Trial},
    seyal_proc::{self, Bench},
    state::{self, State},
    trial::{self, SETTINGS},
};

/// Pixels added around the glyph's changed area when it is learned from the probe key.
const REGION_MARGIN: usize = 8;
/// Consecutive trials whose screen did not return to baseline before the run is abandoned.
const MAX_UNRESTORED: usize = 3;
const MAX_CAPTURE_ERRORS: usize = 5;
/// How long the output-load pane gets to show advancing output (at the start and at the end).
const FLOOD_CONFIRM: Duration = Duration::from_secs(5);
/// The dense block, the typing area, the typing pane's size, the diagnostic text and what moved.
type OutputLoad = (Rect, Rect, (u64, u64), String, diff::Movement);

/// How long the window is watched (at least `trial::MOVING_FRAMES` frames) to see where the output load moves pixels.
const FLOOD_LOOK: Duration = Duration::from_millis(600);
/// Pixels kept clear between the typing area and the output-load pane's moving pixels.
const FLOOD_GUARD_PX: usize = 2 * REGION_MARGIN;
/// The widest typed-glyph region accepted under load, in terminal cells (the margin comes on top).
const MAX_GLYPH_CELLS: usize = 3;
const FLOOD_ENDED: &str = "the output-load program stopped producing output before the run ended";

/// Marks a built result invalid with one more problem and withdraws its latency series.
fn invalidate(value: &mut Value, problem: &str) {
    value["status"] = json!("invalid");
    if let Some(problems) = value["problems"].as_array_mut() {
        problems.push(json!(problem));
    }
    for key in ["latency_ms", "floor_adjusted_ms"] {
        value[key] = json!([]);
    }
    for key in ["stats", "floor_adjusted_stats"] {
        value[key] = Value::Null;
    }
}

fn home() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| io::Error::other("HOME is not set to an absolute path"))
}

fn refresh_hz() -> Option<f64> {
    let mode = CGDisplayCopyDisplayMode(CGMainDisplayID())?;
    let hz = CGDisplayMode::refresh_rate(Some(&mode));
    (hz > 0.0).then_some(hz)
}

/// `check`: reports state, sends no input, opens no capture and never prompts.
pub(crate) fn check() -> io::Result<i32> {
    let state = permissions::read();
    println!("helper: seyal-latency-bench {}", env!("CARGO_PKG_VERSION"));
    println!(
        "identity: {}",
        state.bundle_id.as_deref().unwrap_or(
            "none (not inside an app bundle; macOS would attach permissions to the launching program)"
        )
    );
    println!(
        "accessibility: {}",
        if state.accessibility {
            "granted"
        } else {
            "not granted"
        }
    );
    println!(
        "screen recording: {}",
        if state.screen_recording {
            "granted"
        } else {
            "not granted"
        }
    );
    println!(
        "display: {}",
        if state.display_asleep {
            "asleep"
        } else {
            "awake"
        }
    );
    println!(
        "console: {}",
        if state.console_locked {
            "locked"
        } else {
            "unlocked"
        }
    );
    println!(
        "refresh: {}",
        refresh_hz().map_or("unknown".to_string(), |hz| format!("{hz} Hz"))
    );
    let recorded = state::read(&home()?)?;
    match recorded {
        None => println!("bench window: none recorded (run starts one)"),
        Some(s) if !state.screen_recording => {
            println!(
                "bench window: pid {} recorded; id not looked up (needs Screen Recording)",
                s.pid
            );
        }
        Some(s) => match capture::find_window(s.pid)? {
            Some((info, _)) => println!("bench window: pid {} window id {}", s.pid, info.id),
            None => println!("bench window: pid {} recorded, no window found", s.pid),
        },
    }
    let blockers = permissions::blockers(&state);
    if blockers.is_empty() {
        println!("ready: yes");
        Ok(0)
    } else {
        println!("ready: no ({})", blockers.join("; "));
        Ok(1)
    }
}

/// `run`: one benchmark. Always cleans up the window, its service and its directory.
pub(crate) fn run(args: &RunArgs) -> io::Result<i32> {
    let permission_state = permissions::read();
    let blockers = permissions::blockers(&permission_state);
    if !blockers.is_empty() {
        return Err(io::Error::other(format!(
            "cannot run: {}; `check` shows the state",
            blockers.join("; ")
        )));
    }
    let home = home()?;
    if state::read(&home)?.is_some() {
        return Err(io::Error::other(
            "a bench window is already recorded; run `stop` first",
        ));
    }
    fs::create_dir_all(state::root(&home))?;
    let seyal = fs::canonicalize(&args.seyal)?;
    let mut bench = Bench::launch(&home, &seyal, &args.seyal_sha256)?;
    let recorded = state::write(
        &home,
        &State {
            pid: bench.pid(),
            seyal: seyal.to_string_lossy().into_owned(),
            sha256: bench.sha256.clone(),
        },
    );
    let outcome = recorded.and_then(|()| measure(args, &mut bench, &permission_state));
    let cleanup = bench.shutdown().and_then(|()| state::clear(&home));
    let result = outcome?;
    cleanup?;
    fs::write(
        &args.out,
        serde_json::to_vec_pretty(&result).map_err(io::Error::other)?,
    )?;
    let status = result["status"].as_str().unwrap_or("invalid");
    println!(
        "{status}: p50 {} ms over {} valid trial(s), floor {} ms; result in {}",
        result["stats"]["p50"], result["stats"]["n"], result["floor_ms"], args.out
    );
    if let Some(problems) = result["problems"].as_array().filter(|p| !p.is_empty()) {
        for p in problems {
            println!("problem: {}", p.as_str().unwrap_or("?"));
        }
    }
    Ok(i32::from(status != "ok"))
}

fn wait_for_window(
    bench: &mut Bench,
) -> io::Result<(
    capture::WindowInfo,
    objc2::rc::Retained<objc2_screen_capture_kit::SCWindow>,
)> {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if !bench.alive() {
            return Err(io::Error::other("the Seyal window exited"));
        }
        if let Some(found) = capture::find_window(bench.pid())? {
            return Ok(found);
        }
        sleep(Duration::from_millis(200));
    }
    Err(io::Error::other(
        "the Seyal window never appeared on screen",
    ))
}

fn wait_for_prompt(bench: &Bench, session: &str) -> io::Result<String> {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Some(line) = seyal_proc::last_line(&bench.screen_text(session)?) {
            return Ok(line.to_string());
        }
        sleep(Duration::from_millis(100));
    }
    Err(io::Error::other("the shell showed no prompt"))
}

fn calibrate(args: &RunArgs) -> io::Result<Calibration> {
    let flipper = RefCell::new(Flipper::open()?);
    let (_, window) = flipper.borrow().target()?;
    let mut trials = Vec::new();
    let mut errors = 0;
    for _ in 0..args.calibration {
        let outcome = trial::measure_once(
            &window,
            Watch::Whole,
            &mut || {
                flipper.borrow_mut().flip();
                Ok(())
            },
            &mut || {
                flipper.borrow_mut().flip();
                Ok(())
            },
            &mut |d| flipper.borrow_mut().pump(d),
            &SETTINGS,
        );
        match outcome {
            Ok(o) => trials.push(o.trial),
            Err(e) => {
                errors += 1;
                trials.push(Trial::Invalid {
                    reason: e.to_string(),
                });
                if errors >= MAX_CAPTURE_ERRORS {
                    break;
                }
            }
        }
        flipper.borrow_mut().pump(Duration::from_millis(150));
    }
    if let Some(dir) = &args.save_proof {
        save_proof(Path::new(dir), &flipper, &window)?;
    }
    flipper.into_inner().close();
    Ok(Calibration { trials })
}

/// Writes two synthetic frames (the flip window in each colour) as PNG files.
fn save_proof(
    dir: &Path,
    flipper: &RefCell<Flipper>,
    window: &objc2::rc::Retained<objc2_screen_capture_kit::SCWindow>,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let shared = Shared::default();
    shared.watch(Watch::Off, SETTINGS.pixel_threshold);
    shared.keep_full_frames(true);
    let capture = capture::Capture::start(window, &shared)?;
    let write = |name: &str| -> io::Result<()> {
        flipper.borrow_mut().pump(Duration::from_millis(250));
        let frame = shared
            .latest_full()
            .ok_or_else(|| io::Error::other("no calibration frame to save"))?;
        fs::write(dir.join(name), proof::encode_png(&frame.view())?)
    };
    let first = write("calibration-1.png");
    flipper.borrow_mut().flip();
    let second = write("calibration-2.png");
    capture.stop()?;
    first.and(second)
}

fn measure(
    args: &RunArgs,
    bench: &mut Bench,
    permission_state: &permissions::State,
) -> io::Result<Value> {
    bench.wait_for_content(Duration::from_secs(30))?;
    let (info, seyal_window) = wait_for_window(bench)?;
    let session = bench.first_session()?;
    let flood = if args.output_load {
        let flood = bench.start_flood(&session)?;
        if !bench.flood_running(&flood, FLOOD_CONFIRM) {
            return Err(io::Error::other(
                "the output-load program is not producing output; the run would not measure latency under load",
            ));
        }
        Some(flood)
    } else {
        None
    };
    let prompt = wait_for_prompt(bench, &session)?;
    let pid = bench.pid();

    let calibration = calibrate(args)?;

    calibration::activate(pid);
    sleep(Duration::from_millis(800));
    let key = |ch: char| tap(pid, plan::keycode(ch).unwrap_or(0), Some(ch));
    let erase = || tap(pid, BACKSPACE_KEYCODE, None);
    // With the output load, the typing pane's pixels are everything left of the load pane. The
    // layout gives only fractions of an area whose window offset (sidebars, tab bar, inset) is the
    // window's own (scene::Geometry in seyal-term), so the load pane's pixels are measured
    // instead: what keeps changing while nothing is typed. The probe, and with it every trial's
    // region, is confined to the area left of that.
    let output_load = match &flood {
        Some(_) => {
            let movement =
                trial::moving_bounds(&seyal_window, &mut |d| sleep(d), &SETTINGS, FLOOD_LOOK)?;
            let details = movement.describe();
            if let Some(dir) = &args.save_proof {
                // Numbers only (per-column change counts); no frame of the window is written.
                let counts = json!({"width": movement.width, "height": movement.height,
                    "columns": movement.columns, "dense_edge": movement.dense_edge()});
                fs::write(
                    Path::new(dir).join("moving-columns.json"),
                    serde_json::to_vec(&counts).map_err(io::Error::other)?,
                )?;
            }
            let edge = movement.dense_edge().ok_or_else(|| {
                io::Error::other(format!(
                    "no dense moving block found: the output load is not visible as a scrolling pane; {details}"
                ))
            })?;
            let moving = Rect {
                x: edge,
                y: 0,
                w: movement.width - edge,
                h: movement.height,
            };
            let area = diff::typing_area(&moving, FLOOD_GUARD_PX, movement.width, movement.height)
                .ok_or_else(|| {
                    let (columns, most) = movement.sparse_left_of(edge);
                    io::Error::other(format!(
                        "no room is left of the output-load pane for the typing pane (guard {FLOOD_GUARD_PX} px); {columns} sparse changed column(s) lie left of the dense edge (at most {most} px each; they were ignored for the edge); {details}"
                    ))
                })?;
            let size = bench.session_size(&session)?;
            Some((moving, area, size, details, movement))
        }
        None => None,
    };
    let region = trial::probe_region(
        &seyal_window,
        &mut || key(TRIAL_CHAR),
        &mut || erase(),
        &mut |d| sleep(d),
        &SETTINGS,
        REGION_MARGIN,
        output_load
            .as_ref()
            .map(|(_, area, _, _, movement)| (area, (movement.width, movement.height))),
    )
    .map_err(|e| match &output_load {
        Some((_, _, _, details, _)) => io::Error::other(format!("{e}; {details}")),
        None => e,
    })?;
    if let Some((_, area, (cols, _), details, _)) = &output_load
        && !diff::glyph_width_ok(region.w, area.w, *cols, MAX_GLYPH_CELLS, REGION_MARGIN)
    {
        return Err(io::Error::other(format!(
            "the typed glyph's region is {} px wide, more than {MAX_GLYPH_CELLS} terminal cells of the typing pane ({cols} columns over {} px); it probably reaches the output-load pane, so the run is refused (glyph region {}x{} at {},{}; typing area {}x{} at {},{}); {details}",
            region.w,
            area.w,
            region.w,
            region.h,
            region.x,
            region.y,
            area.w,
            area.h,
            area.x,
            area.y
        )));
    }
    // The second line of defence for the area: nothing that moved during the look may sit inside
    // the region the trials will watch (the region already includes its margin).
    if let Some((_, _, _, details, movement)) = &output_load
        && let Some(why) = movement.region_unquiet(&region)
    {
        return Err(io::Error::other(format!("{why}; {details}")));
    }

    let gaps = plan::schedule(args.trials, args.seed)
        .ok_or_else(|| io::Error::other("invalid trial count"))?;
    let (trials, abort) = run_trials(&seyal_window, region, &gaps, &key, &erase);

    let trace = bench.trace();
    let keys_expected = 2 * (args.trials + 1);
    let seyal_trace = attribution(&trace, keys_expected, args.trials);

    for ch in VERIFY_SEQUENCE.chars() {
        key(ch)?;
        sleep(Duration::from_millis(20));
    }
    sleep(Duration::from_millis(500));
    let verification = plan::verify_typed(&bench.screen_text(&session)?, &prompt, VERIFY_SEQUENCE);

    let flood_problem = flood
        .as_ref()
        .and_then(|f| (!bench.flood_running(f, FLOOD_CONFIRM)).then_some(FLOOD_ENDED));
    let mut value = result::build(
        &trials,
        &calibration,
        Context {
            machine: machine::describe(refresh_hz(), None, permission_state.bundle_id.as_deref()),
            parameters: parameters(args, &bench.sha256, &info, region, output_load.as_ref()),
            input_integrity: json!({
                "ok": verification.ok && abort.is_none(), "expected": verification.expected,
                "found": verification.found, "reason": verification.reason,
                "abort": abort, "sequence": VERIFY_SEQUENCE,
            }),
            seyal_trace,
        },
    );
    if let Some(problem) = flood_problem {
        invalidate(&mut value, problem);
    }
    if let Some(reason) = &abort
        && let Some(problems) = value["problems"].as_array_mut()
    {
        problems.push(Value::String(format!("run abandoned: {reason}")));
    }
    Ok(value)
}

fn run_trials(
    window: &objc2::rc::Retained<objc2_screen_capture_kit::SCWindow>,
    region: Rect,
    gaps: &[u64],
    key: &dyn Fn(char) -> io::Result<()>,
    erase: &dyn Fn() -> io::Result<()>,
) -> (Vec<Trial>, Option<String>) {
    let mut trials = Vec::with_capacity(gaps.len());
    let (mut unrestored, mut errors) = (0, 0);
    for gap in gaps {
        sleep(Duration::from_millis(*gap));
        let outcome = trial::measure_once(
            window,
            Watch::Region(region),
            &mut || key(TRIAL_CHAR),
            &mut || erase(),
            &mut |d| sleep(d),
            &SETTINGS,
        );
        match outcome {
            Ok(o) => {
                if o.restored {
                    unrestored = 0;
                } else {
                    unrestored += 1;
                    let _ = erase();
                    sleep(Duration::from_millis(200));
                }
                trials.push(o.trial);
            }
            Err(e) => {
                errors += 1;
                trials.push(Trial::Invalid {
                    reason: e.to_string(),
                });
            }
        }
        if unrestored >= MAX_UNRESTORED {
            return (
                trials,
                Some("the screen did not return to its baseline after the erase key".into()),
            );
        }
        if errors >= MAX_CAPTURE_ERRORS {
            return (trials, Some("repeated capture or input errors".into()));
        }
    }
    (trials, None)
}

/// Trace marks and, when every posted key produced exactly one `key_to_next_present_queued_us`
/// record, the per-trial values (the first two keys are the probe key and its erase).
fn attribution(
    trace: &crate::seyal_trace::TraceSummary,
    keys_expected: usize,
    trials: usize,
) -> Value {
    let per_trial: Option<Vec<u64>> = (trace.key_to_present_us.len() == keys_expected).then(|| {
        (0..trials)
            .filter_map(|i| trace.key_to_present_us.get(2 + 2 * i).copied())
            .collect()
    });
    json!({
        "marks_us": trace.marks_us,
        "key_to_next_present_queued_us": trace.key_to_present_us,
        "keys_posted": keys_expected,
        "per_trial_key_to_present_us": per_trial,
        "paired": per_trial.is_some(),
        "problems": trace.problems,
        "note": "the window's own clock; ends at the presentation queue, not at visible pixels",
    })
}

fn parameters(
    args: &RunArgs,
    sha256: &str,
    info: &capture::WindowInfo,
    region: Rect,
    output_load: Option<&OutputLoad>,
) -> Value {
    json!({
        "seyal_sha256": sha256, "seyal_commit": args.seyal_commit,
        "trials": args.trials, "calibration_trials": args.calibration, "seed": args.seed,
        "pixel_threshold": SETTINGS.pixel_threshold, "min_changed_pixels": SETTINGS.min_changed,
        "region": {"x": region.x, "y": region.y, "w": region.w, "h": region.h},
        "region_margin_px": REGION_MARGIN,
        "window": {"id": info.id, "width_pt": info.width_pt, "height_pt": info.height_pt},
        "trial_key": TRIAL_CHAR.to_string(), "erase_after_trial": true,
        "capture": "ScreenCaptureKit desktopIndependentWindow, one stream per trial, BGRA",
        "cursor_blink": false,
        "output_load": match output_load {
            Some((moving, area, size, ..)) => seyal_proc::output_load_record(*size, moving, area),
            None => json!({"enabled": false}),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seyal_trace::TraceSummary;

    #[test]
    fn a_stopped_flood_invalidates_the_result_and_withdraws_the_series() {
        let mut value = json!({"status": "ok", "problems": [], "latency_ms": [1.0],
            "floor_adjusted_ms": [0.5], "stats": {"n": 1}, "floor_adjusted_stats": {"n": 1}});
        invalidate(&mut value, FLOOD_ENDED);
        assert_eq!(value["status"], "invalid");
        assert_eq!(value["problems"], json!([FLOOD_ENDED]));
        assert_eq!(value["latency_ms"], json!([]));
        assert!(value["stats"].is_null() && value["floor_adjusted_stats"].is_null());
    }

    #[test]
    fn attribution_pairs_keys_only_when_every_key_has_a_record() {
        let trace = TraceSummary {
            key_to_present_us: vec![9, 9, 100, 5, 200, 5],
            ..TraceSummary::default()
        };
        let paired = attribution(&trace, 6, 2);
        assert_eq!(paired["paired"], true);
        assert_eq!(paired["per_trial_key_to_present_us"], json!([100, 200]));
        let unpaired = attribution(&trace, 8, 3);
        assert_eq!(unpaired["paired"], false);
        assert!(unpaired["per_trial_key_to_present_us"].is_null());
        assert_eq!(
            unpaired["key_to_next_present_queued_us"],
            json!([9, 9, 100, 5, 200, 5])
        );
    }
}
