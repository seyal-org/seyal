//! Command line: `check`, `request`, `run` and `stop`. Parsing only; nothing here touches the system.

pub(crate) const USAGE: &str = "usage (every command must be started through Launch Services, so macOS charges
the permissions to this app and not to the terminal that typed the command):
  open -W -n --stdout OUT --stderr ERR /path/seyal-latency-bench.app --args <command ...>; cat OUT ERR
  (docs/perf-harness.md has a copy-pasteable `bench` shell function; run it from a shell in the
  bench account's own desktop session, not su or ssh; put OUT and ERR in a mode-700 directory in
  its home; path options must be absolute because the app starts with / as its directory;
  Ctrl-C only ends `open`: run `stop`)

commands:
  check
      print identity, Accessibility and Screen Recording state (never prompts), whether the
      display is awake and unlocked, and the bench window id if one is running; sends no input.
      Warns when not started through Launch Services: the state is then the terminal's
  request
      ask macOS to show its standard Accessibility and Screen Recording prompts for this app
      (only for a permission not yet granted; run it once in the bench account, then toggle the
      app on in System Settings > Privacy & Security and run `check`); captures nothing, sends
      no input, starts no window, writes no files. Refused unless started through Launch Services
  run --seyal <path/to/seyal-term> --seyal-sha256 <hex> --out <result.json>
      [--seyal-commit <hex>] [--trials N] [--calibration N] [--seed N] [--save-proof <dir>]
      [--output-load]
      launch the bench window (refused unless the binary's SHA-256 matches) in a private HOME, calibrate the capture floor, time N keys
      (default 200), type a known sequence and verify the screen, write result.json, clean up.
      --output-load adds a second pane to the right of the typing pane that runs /usr/bin/awk
      printing numbered lines forever (every visible row changes as it scrolls), so keys are
      timed while the window redraws that pane; the timed region stays inside the typing pane's
      area. Results are filed under their own row (input_to_visible_latency_under_output)
      Refused unless started through Launch Services and both permissions are granted
  stop
      end the bench window and its service, stop capture, remove its private directory";

/// The `open` recipe every refusal and warning points to.
const RECIPE: &str = "start it through Launch Services: open -W -n --stdout OUT --stderr ERR \
/path/seyal-latency-bench.app --args <command>; cat OUT ERR (see docs/perf-harness.md)";

/// Whether a command may proceed, given how the helper was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Launch {
    Proceed,
    /// Proceed, but print this line first.
    Warn(String),
    /// Do not run; print this message.
    Refuse(String),
}

/// macOS charges Accessibility and Screen Recording to the "responsible process". A helper typed
/// into a shell is charged to that shell's app; one started by Launch Services (`open`) has the
/// launchd parent (pid 1) and is charged to itself. The test catches accidental shell starts only;
/// it is not a guarantee (an orphaned shell-started process also has parent 1 and would still be
/// charged to the terminal), so the owner must read the app name in the permission prompt. `request` and `run` need the latter; `check`
/// and `stop` still work but `check` says whose state it reports.
pub(crate) fn launch_policy(command: &Command, parent_pid: u32) -> Launch {
    let by_launchd = parent_pid == 1;
    match command {
        Command::Request | Command::Run(_) if !by_launchd => Launch::Refuse(format!(
            "{} must not be typed into a shell: macOS would charge the permissions to the terminal, not this app; {RECIPE}",
            if matches!(command, Command::Request) {
                "request"
            } else {
                "run"
            }
        )),
        Command::Check if !by_launchd => Launch::Warn(format!(
            "warning: not started through Launch Services (parent pid {parent_pid}); the permissions below belong to the launching app, not the helper, and `identity:` is only the bundle id; {RECIPE}"
        )),
        _ => Launch::Proceed,
    }
}

pub(crate) const DEFAULT_TRIALS: usize = 200;
pub(crate) const DEFAULT_CALIBRATION: usize = 40;
pub(crate) const DEFAULT_SEED: u64 = 20_260_101;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunArgs {
    pub(crate) seyal: String,
    pub(crate) seyal_sha256: String,
    pub(crate) seyal_commit: Option<String>,
    pub(crate) out: String,
    pub(crate) trials: usize,
    pub(crate) calibration: usize,
    pub(crate) seed: u64,
    pub(crate) save_proof: Option<String>,
    pub(crate) output_load: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Check,
    Request,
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

/// A lower-case hex argument of exactly `len` digits (a full SHA-256) or, for `len` 40, 7 to 40.
fn hex(flag: &str, value: Option<&String>, len: usize) -> Result<String, UsageError> {
    let v = value.ok_or_else(|| usage(format!("{flag} needs a value")))?;
    let fits = if len == 64 {
        v.len() == 64
    } else {
        (7..=len).contains(&v.len())
    };
    if fits && v.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(v.to_ascii_lowercase())
    } else {
        Err(usage(format!(
            "{flag} needs a hexadecimal value of the right length"
        )))
    }
}

/// A path option must be absolute: Launch Services starts the app with `/` as its directory, so
/// a relative output path would only fail after the trials and lose the run.
fn absolute(flag: &str, value: Option<&String>) -> Result<String, UsageError> {
    let v = value.ok_or_else(|| usage(format!("{flag} needs a path")))?;
    if v.starts_with('/') {
        Ok(v.clone())
    } else {
        Err(usage(format!(
            "{flag} needs an absolute path (the app starts with / as its directory), got {v}"
        )))
    }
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
        "check" | "stop" | "request" => match rest.first() {
            Some(extra) => Err(usage(format!("{command} takes no arguments (got {extra})"))),
            None if command == "check" => Ok(Command::Check),
            None if command == "request" => Ok(Command::Request),
            None => Ok(Command::Stop),
        },
        "run" => parse_run(rest).map(Command::Run),
        other => Err(usage(format!("unknown command {other}"))),
    }
}

fn parse_run(rest: &[String]) -> Result<RunArgs, UsageError> {
    let (mut seyal, mut out, mut save_proof, mut sha, mut commit) = (None, None, None, None, None);
    let (mut trials, mut calibration, mut seed) =
        (DEFAULT_TRIALS, DEFAULT_CALIBRATION, DEFAULT_SEED);
    let mut output_load = false;
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        if flag == "--output-load" {
            output_load = true;
            continue;
        }
        let value = it.next();
        match flag.as_str() {
            "--seyal" => seyal = Some(absolute(flag, value)?),
            "--seyal-sha256" => sha = Some(hex(flag, value, 64)?),
            "--seyal-commit" => commit = Some(hex(flag, value, 40)?),
            "--out" => out = Some(absolute(flag, value)?),
            "--save-proof" => save_proof = Some(absolute(flag, value)?),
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
        seyal_sha256: sha
            .ok_or_else(|| usage("run needs --seyal-sha256 <hex> (shasum -a 256 <binary>)"))?,
        seyal_commit: commit,
        out: out.ok_or_else(|| usage("run needs --out <file>"))?,
        trials,
        calibration,
        seed,
        save_proof,
        output_load,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    /// `run` with the mandatory options plus `extra`.
    fn run_with(extra: &[&str]) -> Result<Command, UsageError> {
        let mut list = vec!["run", "--seyal", "/s", "--seyal-sha256", SHA, "--out", "/o"];
        list.extend_from_slice(extra);
        parse(&args(&list))
    }

    #[test]
    fn only_a_launchd_parent_may_request_or_run() {
        let run = run_with(&[]).unwrap();
        for (command, name) in [(Command::Request, "request"), (run, "run")] {
            assert_eq!(launch_policy(&command, 1), Launch::Proceed);
            for parent in [0, 2, 4321] {
                let Launch::Refuse(why) = launch_policy(&command, parent) else {
                    panic!("{name} was not refused for parent {parent}");
                };
                assert!(why.contains(name) && why.contains("open -W -n"));
            }
        }
    }

    #[test]
    fn check_warns_and_stop_proceeds_whatever_the_parent() {
        assert_eq!(launch_policy(&Command::Check, 1), Launch::Proceed);
        let Launch::Warn(line) = launch_policy(&Command::Check, 777) else {
            panic!("check did not warn");
        };
        assert!(line.contains("belong to the launching app") && line.contains("bundle id"));
        assert_eq!(launch_policy(&Command::Stop, 1), Launch::Proceed);
        assert_eq!(launch_policy(&Command::Stop, 777), Launch::Proceed);
        assert_eq!(launch_policy(&Command::Help, 777), Launch::Proceed);
    }

    #[test]
    fn simple_commands_take_no_arguments() {
        assert_eq!(parse(&args(&["check"])), Ok(Command::Check));
        assert_eq!(parse(&args(&["stop"])), Ok(Command::Stop));
        assert_eq!(parse(&args(&["request"])), Ok(Command::Request));
        assert!(parse(&args(&["request", "--now"])).is_err());
        assert_eq!(parse(&args(&[])), Ok(Command::Help));
        assert!(parse(&args(&["check", "--now"])).is_err());
        assert!(parse(&args(&["start"])).is_err());
    }

    #[test]
    fn run_parses_every_option_and_applies_defaults() {
        let Ok(Command::Run(a)) = run_with(&[]) else {
            panic!("run did not parse");
        };
        assert_eq!((a.trials, a.calibration, a.seed), (200, 40, DEFAULT_SEED));
        assert_eq!((a.save_proof, a.seyal_commit), (None, None));
        assert!(!a.output_load);
        assert_eq!(a.seyal_sha256, SHA);
        let Ok(Command::Run(b)) = run_with(&[
            "--trials",
            "5",
            "--calibration",
            "12",
            "--seed",
            "9",
            "--save-proof",
            "/d",
            "--seyal-commit",
            "ABCDEF1",
        ]) else {
            panic!("run did not parse");
        };
        assert_eq!((b.trials, b.calibration, b.seed), (5, 12, 9));
        assert_eq!(b.save_proof.as_deref(), Some("/d"));
        assert_eq!(b.seyal_commit.as_deref(), Some("abcdef1"));
    }

    #[test]
    fn output_load_is_an_opt_in_flag_of_run() {
        let Ok(Command::Run(a)) = run_with(&["--output-load", "--trials", "5"]) else {
            panic!("run did not parse");
        };
        assert!(a.output_load && a.trials == 5);
        assert!(parse(&args(&["check", "--output-load"])).is_err());
    }

    #[test]
    fn path_options_must_be_absolute() {
        for (flag, relative) in [("--seyal", "s"), ("--out", "o"), ("--save-proof", "d")] {
            let mut list = vec!["run", "--seyal", "/s", "--seyal-sha256", SHA, "--out", "/o"];
            let position = list.iter().position(|a| *a == flag);
            match position {
                Some(i) => list[i + 1] = relative,
                None => list.extend_from_slice(&[flag, relative]),
            }
            let Err(error) = parse(&args(&list)) else {
                panic!("{flag} {relative} was accepted");
            };
            assert!(
                error.0.contains(flag) && error.0.contains("absolute"),
                "{error}"
            );
        }
        assert!(
            parse(&args(&[
                "run",
                "--seyal",
                "/s",
                "--seyal-sha256",
                SHA,
                "--out",
                "/o",
                "--save-proof",
                "/d"
            ]))
            .is_ok()
        );
    }

    #[test]
    fn run_rejects_missing_and_out_of_range_values() {
        assert!(parse(&args(&["run", "--out", "o"])).is_err());
        assert!(parse(&args(&["run", "--seyal", "s", "--seyal-sha256", SHA])).is_err());
        assert!(run_with(&["--trials", "0"]).is_err());
        assert!(run_with(&["--trials", "x"]).is_err());
        assert!(run_with(&["--calibration", "2"]).is_err());
        assert!(run_with(&["--wat", "1"]).is_err());
        assert!(run_with(&["--seyal-commit", "xyz"]).is_err());
        assert!(run_with(&["--trials"]).is_err());
    }

    #[test]
    fn the_binary_hash_is_mandatory_and_must_be_a_full_sha256() {
        assert!(parse(&args(&["run", "--seyal", "s", "--out", "o"])).is_err());
        for bad in [
            "abc",
            &SHA[..63],
            &format!("{SHA}0"),
            &SHA.replace('0', "g"),
        ] {
            assert!(
                parse(&args(&[
                    "run",
                    "--seyal",
                    "s",
                    "--seyal-sha256",
                    bad,
                    "--out",
                    "o"
                ]))
                .is_err(),
                "{bad}"
            );
        }
    }
}
