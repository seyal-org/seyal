//! The `result.json` schema (`seyal-latency/1`) and the arithmetic that fills it: floor
//! subtraction, trial validity and the verdict. Pure, so the whole file shape is unit tested
//! without a display.

use serde_json::{Value, json};

use super::stats::{Summary, subtract_floor};

pub(crate) const SCHEMA: &str = "seyal-latency/1";
/// Fewest valid calibration samples for which a floor is stated and subtracted.
pub(crate) const MIN_CALIBRATION: usize = 10;

/// One timed trial: a latency, or the reason it cannot be counted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Trial {
    Valid { raw_ms: f64 },
    Invalid { reason: String },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Calibration {
    pub(crate) trials: Vec<Trial>,
}

fn valid(trials: &[Trial]) -> Vec<f64> {
    trials
        .iter()
        .filter_map(|t| match t {
            Trial::Valid { raw_ms } => Some(*raw_ms),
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
            Trial::Valid { .. } => None,
        })
        .collect()
}

/// Everything `build` needs besides the trials.
pub(crate) struct Context {
    /// Machine, display and build metadata (free-form object).
    pub(crate) machine: Value,
    /// The helper's parameters (region, thresholds, seed, trial count).
    pub(crate) parameters: Value,
    /// `{ok, expected, found, reason}` from the typed-sequence check.
    pub(crate) input_integrity: Value,
    /// Marks and key delays from the Seyal trace, or null.
    pub(crate) seyal_trace: Value,
}

/// The finished result. `status` is `ok` only with a stated floor, at least one valid trial and
/// intact input; otherwise it is `invalid` and says why, and no latency is reported as a result.
pub(crate) fn build(trials: &[Trial], calibration: &Calibration, ctx: Context) -> Value {
    let raw = valid(trials);
    let calib = valid(&calibration.trials);
    let calib_summary = Summary::of(&calib);
    let floor = if calib.len() >= MIN_CALIBRATION {
        calib_summary.as_ref().map(|s| s.p50)
    } else {
        None
    };
    let integrity_ok = ctx.input_integrity["ok"].as_bool() == Some(true);
    let mut problems = Vec::new();
    if floor.is_none() {
        problems.push(format!(
            "calibration has {} valid sample(s); {MIN_CALIBRATION} are needed to state a floor",
            calib.len()
        ));
    }
    if raw.is_empty() {
        problems.push("no valid trial".to_string());
    }
    if !integrity_ok {
        problems.push("typed input was lost, reordered or duplicated".to_string());
    }
    let (latency, clamped) = match floor {
        Some(f) if problems.is_empty() => subtract_floor(&raw, f),
        _ => (Vec::new(), 0),
    };
    json!({
        "schema": SCHEMA,
        "status": if problems.is_empty() { "ok" } else { "invalid" },
        "problems": problems,
        "unit": "ms",
        "trials_requested": trials.len(),
        "floor_ms": floor,
        "floor_clamped": clamped,
        "latency_ms": latency,
        "stats": Summary::of(&latency).map(|s| s.to_json()),
        "raw_ms": raw,
        "raw_stats": Summary::of(&raw).map(|s| s.to_json()),
        "invalid_trials": invalid(trials),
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
        "note": "capture timestamps include display refresh and capture-pipeline latency; floor_ms is the measured floor and is already subtracted from latency_ms; not photon-level",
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
    fn floor_is_subtracted_and_both_series_are_kept() {
        let r = build(
            &valid_trials(&[20.0, 22.0, 30.0]),
            &calibration(12, 8.0),
            ctx(true),
        );
        assert_eq!(r["schema"], SCHEMA);
        assert_eq!(r["status"], "ok");
        assert_eq!(r["floor_ms"], 8.0);
        assert_eq!(r["latency_ms"], json!([12.0, 14.0, 22.0]));
        assert_eq!(r["raw_ms"], json!([20.0, 22.0, 30.0]));
        assert_eq!(r["stats"]["p50"], 14.0);
        assert_eq!(r["calibration"]["n"], 12);
        assert_eq!(r["machine"]["os"], "test");
    }

    #[test]
    fn invalid_trials_are_listed_with_their_reason_and_never_counted() {
        let mut trials = valid_trials(&[20.0]);
        trials.insert(
            0,
            Trial::Invalid {
                reason: "no change within 500 ms".into(),
            },
        );
        let r = build(&trials, &calibration(10, 5.0), ctx(true));
        assert_eq!(
            r["invalid_trials"],
            json!([{"trial": 0, "reason": "no change within 500 ms"}])
        );
        assert_eq!(r["stats"]["n"], 1);
        assert_eq!(r["trials_requested"], 2);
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
    fn no_valid_trial_is_invalid_not_zero() {
        let none = vec![Trial::Invalid { reason: "x".into() }];
        let r = build(&none, &calibration(10, 8.0), ctx(true));
        assert_eq!(r["status"], "invalid");
        assert!(r["stats"].is_null());
    }

    #[test]
    fn samples_below_the_floor_are_clamped_and_counted() {
        let r = build(
            &valid_trials(&[5.0, 20.0]),
            &calibration(10, 8.0),
            ctx(true),
        );
        assert_eq!(r["latency_ms"], json!([0.0, 12.0]));
        assert_eq!(r["floor_clamped"], 1);
    }
}
