//! `seyal-latency-bench`: input-to-visible latency of the Seyal window, measured from outside it.
//!
//! Opt-in (cargo feature `latency-bench`, macOS only). It posts real key events to one process
//! and observes one window's pixels; see docs/perf-harness.md for scope, permissions and limits.

#[cfg(target_os = "macos")]
mod cli;
#[cfg(target_os = "macos")]
mod diff;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod machine;
#[cfg(target_os = "macos")]
mod plan;
#[cfg(target_os = "macos")]
mod proof;
#[cfg(target_os = "macos")]
mod request;
#[cfg(target_os = "macos")]
mod result;
#[cfg(target_os = "macos")]
mod run;
#[cfg(target_os = "macos")]
mod seyal_proc;
#[cfg(target_os = "macos")]
mod seyal_trace;
#[cfg(target_os = "macos")]
mod state;
#[cfg(target_os = "macos")]
mod stats;
#[cfg(target_os = "macos")]
mod trial;

#[cfg(target_os = "macos")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match cli::parse(&args) {
        Err(error) => {
            eprintln!("seyal-latency-bench: {error}\n{}", cli::USAGE);
            2
        }
        Ok(cli::Command::Help) => {
            println!("{}", cli::USAGE);
            0
        }
        Ok(command) => match dispatch(command) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("seyal-latency-bench: {error}");
                2
            }
        },
    };
    std::process::exit(code);
}

#[cfg(target_os = "macos")]
fn dispatch(command: cli::Command) -> std::io::Result<i32> {
    match cli::launch_policy(&command, std::os::unix::process::parent_id()) {
        cli::Launch::Proceed => {}
        cli::Launch::Warn(line) => println!("{line}"),
        cli::Launch::Refuse(why) => return Err(std::io::Error::other(why)),
    }
    match command {
        cli::Command::Check => run::check(),
        cli::Command::Request => {
            let state = mac::permissions::read();
            let mut prompter = mac::permissions::Prompter;
            println!("{}", request::request(&state, &mut prompter));
            Ok(0)
        }
        cli::Command::Run(args) => run::run(&args),
        cli::Command::Stop => {
            let home = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .ok_or_else(|| std::io::Error::other("HOME is not set"))?;
            println!("{}", seyal_proc::stop_recorded(&home)?);
            Ok(0)
        }
        cli::Command::Help => Ok(0),
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("seyal-latency-bench needs macOS (ScreenCaptureKit and CGEvent)");
    std::process::exit(2);
}
