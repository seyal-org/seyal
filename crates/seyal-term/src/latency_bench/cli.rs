//! Command line: `check`, `run` and `stop`. Parsing only; nothing here touches the system.

pub(crate) const USAGE: &str = "usage:
  seyal-latency-bench check
      print identity, Accessibility and Screen Recording state (never prompts), whether the
      display is awake and unlocked, and the bench window id if one is running; sends no input
  seyal-latency-bench run --seyal <path/to/seyal-term> --out <result.json>
                          [--trials N] [--calibration N] [--seed N] [--save-proof <dir>]
      launch the bench window in a private HOME, calibrate the capture floor, time N keys
      (default 200), type a known sequence and verify the screen, write result.json, clean up
  seyal-latency-bench stop
      end the bench window and its service, stop capture, remove its private directory";

pub(crate) const DEFAULT_TRIALS: usize = 200;
pub(crate) const DEFAULT_CALIBRATION: usize = 40;
pub(crate) const DEFAULT_SEED: u64 = 20_260_101;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunArgs {
    pub(crate) seyal: String,
    pub(crate) out: String,
    pub(crate) trials: usize,
    pub(crate) calibration: usize,
    pub(crate) seed: u64,
    pub(crate) save_proof: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Check,
    Run(RunArgs),
    Stop,
    Help,
}

/// A command line the helper cannot act on; the message names the offending option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageError(pub(crate) String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

fn usage(message: impl Into<String>) -> UsageError {
    UsageError(message.into())
}

fn number<T: std::str::FromStr>(flag: &str, value: Option<&String>) -> Result<T, UsageError> {
    value
        .ok_or_else(|| usage(format!("{flag} needs a value")))?
        .parse()
        .map_err(|_| usage(format!("{flag} needs a number")))
}

pub(crate) fn parse(args: &[String]) -> Result<Command, UsageError> {
    let Some((command, rest)) = args.split_first() else {
        return Ok(Command::Help);
    };
    match command.as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "check" | "stop" => match rest.first() {
            Some(extra) => Err(usage(format!("{command} takes no arguments (got {extra})"))),
            None if command == "check" => Ok(Command::Check),
            None => Ok(Command::Stop),
        },
        "run" => parse_run(rest).map(Command::Run),
        other => Err(usage(format!("unknown command {other}"))),
    }
}

fn parse_run(rest: &[String]) -> Result<RunArgs, UsageError> {
    let (mut seyal, mut out, mut save_proof) = (None, None, None);
    let (mut trials, mut calibration, mut seed) =
        (DEFAULT_TRIALS, DEFAULT_CALIBRATION, DEFAULT_SEED);
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let value = it.next();
        match flag.as_str() {
            "--seyal" => seyal = Some(value.ok_or_else(|| usage("--seyal needs a path"))?.clone()),
            "--out" => out = Some(value.ok_or_else(|| usage("--out needs a path"))?.clone()),
            "--save-proof" => {
                save_proof = Some(
                    value
                        .ok_or_else(|| usage("--save-proof needs a directory"))?
                        .clone(),
                )
            }
            "--trials" => trials = number(flag, value)?,
            "--calibration" => calibration = number(flag, value)?,
            "--seed" => seed = number(flag, value)?,
            other => return Err(usage(format!("unknown option {other}"))),
        }
    }
    if crate::plan::schedule(trials, seed).is_none() {
        return Err(usage(format!(
            "--trials must be between 1 and {}",
            crate::plan::MAX_TRIALS
        )));
    }
    if !(crate::result::MIN_CALIBRATION..=crate::plan::MAX_TRIALS).contains(&calibration) {
        return Err(usage(format!(
            "--calibration must be between {} and {}",
            crate::result::MIN_CALIBRATION,
            crate::plan::MAX_TRIALS
        )));
    }
    Ok(RunArgs {
        seyal: seyal.ok_or_else(|| usage("run needs --seyal <path>"))?,
        out: out.ok_or_else(|| usage("run needs --out <file>"))?,
        trials,
        calibration,
        seed,
        save_proof,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn simple_commands_take_no_arguments() {
        assert_eq!(parse(&args(&["check"])), Ok(Command::Check));
        assert_eq!(parse(&args(&["stop"])), Ok(Command::Stop));
        assert_eq!(parse(&args(&[])), Ok(Command::Help));
        assert!(parse(&args(&["check", "--now"])).is_err());
        assert!(parse(&args(&["start"])).is_err());
    }

    #[test]
    fn run_parses_every_option_and_applies_defaults() {
        let Ok(Command::Run(a)) = parse(&args(&[
            "run",
            "--seyal",
            "/x/seyal-term",
            "--out",
            "r.json",
        ])) else {
            panic!("run did not parse");
        };
        assert_eq!((a.trials, a.calibration, a.seed), (200, 40, DEFAULT_SEED));
        assert_eq!(a.save_proof, None);
        let Ok(Command::Run(b)) = parse(&args(&[
            "run",
            "--seyal",
            "s",
            "--out",
            "o",
            "--trials",
            "5",
            "--calibration",
            "12",
            "--seed",
            "9",
            "--save-proof",
            "d",
        ])) else {
            panic!("run did not parse");
        };
        assert_eq!((b.trials, b.calibration, b.seed), (5, 12, 9));
        assert_eq!(b.save_proof.as_deref(), Some("d"));
    }

    #[test]
    fn run_rejects_missing_and_out_of_range_values() {
        assert!(parse(&args(&["run", "--out", "o"])).is_err());
        assert!(parse(&args(&["run", "--seyal", "s"])).is_err());
        assert!(
            parse(&args(&[
                "run", "--seyal", "s", "--out", "o", "--trials", "0"
            ]))
            .is_err()
        );
        assert!(
            parse(&args(&[
                "run", "--seyal", "s", "--out", "o", "--trials", "x"
            ]))
            .is_err()
        );
        assert!(
            parse(&args(&[
                "run",
                "--seyal",
                "s",
                "--out",
                "o",
                "--calibration",
                "2"
            ]))
            .is_err()
        );
        assert!(parse(&args(&["run", "--seyal", "s", "--out", "o", "--wat", "1"])).is_err());
        assert!(parse(&args(&["run", "--seyal", "s", "--out"])).is_err());
    }
}
