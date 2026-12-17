//! The `result.json` schema (`seyal-latency/1`) and the arithmetic that fills it: floor
//! subtraction, trial validity and the verdict. Pure, so the whole file shape is unit tested
//! without a display.

use serde_json::{Value, json};

use super::stats::{Summary, subtract_floor};

pub(crate) const SCHEMA: &str = "seyal-latency/1";
/// Fewest valid calibration samples for which a floor is stated and subtracted.
pub(crate) const MIN_CALIBRATION: usize = 10;

/// One timed trial: a latency, a lower bound, or the reason it cannot be counted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Trial {
    Valid {
        raw_ms: f64,
    },
    /// No change was seen within the observation limit: the latency is at least `min_ms`. It is
    /// counted in the statistics at that bound, never dropped.
    Censored {
        min_ms: f64,
    },
    Invalid {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Calibration {
    pub(crate) trials: Vec<Trial>,
}

/// Largest share of trials that may be censored or excluded before the run is invalid: past it
/// the remaining numbers would be an optimistic subset.
pub(crate) const MAX_UNCOUNTED_FRACTION: f64 = 0.02;

fn valid(trials: &[Trial]) -> Vec<f64> {
    trials
        .iter()
        .filter_map(|t| match t {
            Trial::Valid { raw_ms } => Some(*raw_ms),
            _ => None,
        })
        .collect()
}

/// Valid latencies plus the lower bounds of censored trials, in trial order.
fn counted(trials: &[Trial]) -> Vec<f64> {
    trials
        .iter()
        .filter_map(|t| match t {
            Trial::Valid { raw_ms } => Some(*raw_ms),
            Trial::Censored { min_ms } => Some(*min_ms),
            Trial::Invalid { .. } => None,
        })
        .collect()
}

fn invalid(trials: &[Trial]) -> Vec<Value> {
    trials
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match t {
            Trial::Invalid { reason } => Some(json!({"trial": i, "reason": reason})),
            _ => None,
        })
        .collect()
}

fn censored(trials: &[Trial]) -> Vec<Value> {
    trials
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match t {
            Trial::Censored { min_ms } => Some(json!({"trial": i, "at_least_ms": min_ms})),
            _ => None,
        })
        .collect()
}

/// Everything `build` needs besides the trials.
pub(crate) struct Context {
    /// Machine, display and build metadata (free-form object).
    pub(crate) machine: Value,
    /// The helper's parameters (region, thresholds, seed, trial count, binary hash).
    pub(crate) parameters: Value,
    /// `{ok, expected, found, reason}` from the typed-sequence check.
    pub(crate) input_integrity: Value,
    /// Marks and key delays from the Seyal trace, or null.
    pub(crate) seyal_trace: Value,
}

/// The finished result. `latency_ms` and `stats` are the raw capture-to-post times (censored
/// trials counted at their lower bound). The floor-adjusted series is reported separately.
/// `status` is `ok` only with a stated floor, a counted trial, intact input and at most
/// `MAX_UNCOUNTED_FRACTION` of trials censored or excluded; otherwise it is `invalid` and says
/// why, and no latency series is reported.
pub(crate) fn build(trials: &[Trial], calibration: &Calibration, ctx: Context) -> Value {
    let values = counted(trials);
    let calib = valid(&calibration.trials);
    let calib_summary = Summary::of(&calib);
    let floor = if calib.len() >= MIN_CALIBRATION {
        calib_summary.as_ref().map(|s| s.p50)
    } else {
        None
    };
    let censored_list = censored(trials);
    let invalid_list = invalid(trials);
    let uncounted = censored_list.len() + invalid_list.len();
    let integrity_ok = ctx.input_integrity["ok"].as_bool() == Some(true);
    let mut problems = Vec::new();
    if floor.is_none() {
        problems.push(format!(
            "calibration has {} valid sample(s); {MIN_CALIBRATION} are needed to state a floor",
            calib.len()
        ));
    }
    if values.is_empty() {
        problems.push("no counted trial".to_string());
    }
    if !trials.is_empty() && uncounted as f64 / trials.len() as f64 > MAX_UNCOUNTED_FRACTION {
        problems.push(format!(
            "{uncounted} of {} trials were censored (slower than the observation limit) or excluded; more than {:.0}% makes any subset optimistic",
            trials.len(),
            MAX_UNCOUNTED_FRACTION * 100.0
        ));
    }
    if !integrity_ok {
        problems.push("typed input was lost, reordered or duplicated".to_string());
    }
    let report = problems.is_empty();
    let latency = if report { values } else { Vec::new() };
    let (adjusted, clamped) = match floor {
        Some(f) if report => subtract_floor(&latency, f),
        _ => (Vec::new(), 0),
    };
    json!({
        "schema": SCHEMA,
        "status": if report { "ok" } else { "invalid" },
        "problems": problems,
        "unit": "ms",
        "trials_requested": trials.len(),
        "latency_ms": latency,
        "stats": Summary::of(&latency).map(|s| s.to_json()),
        "censored_trials": censored_list,
        "invalid_trials": invalid_list,
        "floor_ms": floor,
        "floor_adjusted_ms": adjusted,
        "floor_adjusted_stats": Summary::of(&adjusted).map(|s| s.to_json()),
        "floor_clamped": clamped,
        "calibration": {
            "n": calib.len(),
            "samples_ms": calib,
            "stats": calib_summary.map(|s| s.to_json()),
            "invalid": invalid(&calibration.trials),
        },
        "input_integrity": ctx.input_integrity,
        "parameters": ctx.parameters,
        "machine": ctx.machine,
        "seyal_trace": ctx.seyal_trace,
        "note": "latency_ms is key post to the first captured frame that shows the glyph, uncorrected; it includes display refresh and the capture pipeline. floor_ms is the separately measured capture floor and floor_adjusted_ms is that series minus the floor (a derived view, not the headline). Censored trials are counted at their lower bound. Not photon-level",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(integrity_ok: bool) -> Context {
        Context {
            machine: json!({"os": "test"}),
            parameters: json!({}),
            input_integrity: json!({"ok": integrity_ok}),
            seyal_trace: Value::Null,
        }
    }

    fn valid_trials(ms: &[f64]) -> Vec<Trial> {
        ms.iter().map(|&raw_ms| Trial::Valid { raw_ms }).collect()
    }

    fn calibration(n: usize, ms: f64) -> Calibration {
        Calibration {
            trials: valid_trials(&vec![ms; n]),
        }
    }

    #[test]
    fn the_headline_is_raw_and_the_floor_adjusted_series_is_separate() {
        let r = build(
            &valid_trials(&[20.0, 22.0, 30.0]),
            &calibration(12, 8.0),
            ctx(true),
        );
        assert_eq!(r["schema"], SCHEMA);
        assert_eq!(r["status"], "ok");
        assert_eq!(r["latency_ms"], json!([20.0, 22.0, 30.0]));
        assert_eq!(r["stats"]["p50"], 22.0);
        assert_eq!(r["floor_ms"], 8.0);
        assert_eq!(r["floor_adjusted_ms"], json!([12.0, 14.0, 22.0]));
        assert_eq!(r["floor_adjusted_stats"]["p50"], 14.0);
        assert_eq!(r["calibration"]["n"], 12);
        assert_eq!(r["machine"]["os"], "test");
    }

    #[test]
    fn a_few_excluded_trials_are_listed_with_their_reason() {
        let mut trials = valid_trials(&vec![20.0; 99]);
        trials.insert(
            0,
            Trial::Invalid {
                reason: "a frame changed before the stimulus was posted".into(),
            },
        );
        let r = build(&trials, &calibration(10, 5.0), ctx(true));
        assert_eq!(r["status"], "ok");
        assert_eq!(r["invalid_trials"][0]["trial"], 0);
        assert_eq!(r["stats"]["n"], 99);
        assert_eq!(r["trials_requested"], 100);
    }

    #[test]
    fn slow_trials_are_counted_at_their_lower_bound_not_dropped() {
        let mut trials = valid_trials(&vec![10.0; 99]);
        trials.push(Trial::Censored { min_ms: 700.0 });
        let r = build(&trials, &calibration(10, 5.0), ctx(true));
        assert_eq!(r["status"], "ok");
        assert_eq!(r["stats"]["n"], 100);
        assert_eq!(r["stats"]["max"], 700.0);
        assert_eq!(
            r["censored_trials"],
            json!([{"trial": 99, "at_least_ms": 700.0}])
        );
    }

    #[test]
    fn more_than_two_percent_censored_or_excluded_makes_the_run_invalid() {
        let mut trials = valid_trials(&vec![10.0; 95]);
        trials.extend(vec![Trial::Censored { min_ms: 700.0 }; 3]);
        trials.extend(vec![Trial::Invalid { reason: "x".into() }; 2]);
        let r = build(&trials, &calibration(10, 5.0), ctx(true));
        assert_eq!(r["status"], "invalid");
        assert_eq!(r["latency_ms"], json!([]));
        assert!(r["stats"].is_null());
        assert_eq!(r["censored_trials"].as_array().map(Vec::len), Some(3));
        assert!(
            r["problems"][0]
                .as_str()
                .expect("text")
                .contains("5 of 100")
        );
        // exactly 2% is still fine
        let mut ok = valid_trials(&vec![10.0; 98]);
        ok.extend(vec![Trial::Censored { min_ms: 700.0 }; 2]);
        assert_eq!(build(&ok, &calibration(10, 5.0), ctx(true))["status"], "ok");
    }

    #[test]
    fn too_little_calibration_gives_no_latency_numbers() {
        let r = build(&valid_trials(&[20.0]), &calibration(3, 8.0), ctx(true));
        assert_eq!(r["status"], "invalid");
        assert!(r["floor_ms"].is_null());
        assert_eq!(r["latency_ms"], json!([]));
        assert!(r["stats"].is_null());
        assert!(
            r["problems"][0]
                .as_str()
                .expect("text")
                .contains("calibration")
        );
    }

    #[test]
    fn lost_input_invalidates_the_run() {
        let r = build(&valid_trials(&[20.0]), &calibration(10, 8.0), ctx(false));
        assert_eq!(r["status"], "invalid");
        assert_eq!(r["latency_ms"], json!([]));
    }

    #[test]
    fn no_counted_trial_is_invalid_not_zero() {
        let none = vec![Trial::Invalid { reason: "x".into() }];
        let r = build(&none, &calibration(10, 8.0), ctx(true));
        assert_eq!(r["status"], "invalid");
        assert!(r["stats"].is_null());
    }

    #[test]
    fn samples_below_the_floor_are_clamped_in_the_adjusted_series_only() {
        let r = build(
            &valid_trials(&[5.0, 20.0]),
            &calibration(10, 8.0),
            ctx(true),
        );
        assert_eq!(r["latency_ms"], json!([5.0, 20.0]));
        assert_eq!(r["floor_adjusted_ms"], json!([0.0, 12.0]));
        assert_eq!(r["floor_clamped"], 1);
    }
}
