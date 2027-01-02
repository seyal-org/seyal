use super::*;

const USAGE: &str = "Usage: seyal [--session NAME] [--window-size WIDTHxHEIGHT]
       seyal --help | --version
       seyal session list | session start NAME
       seyal --stop-all    Stop all background services and their shells

With no arguments, open the terminal window.";

#[cfg(feature = "embedded")]
const EMBEDDED_USAGE: &str = "Embedded modes:
  --service [--session NAME]    Run a background service without a window
  --ctl [--session NAME] ...    Run a CLI action (help lists actions)
  --mcp [--session NAME]        Serve MCP over standard input and output
  --local                       Open a window with its own runtime
  --snapshot FILE [--size WIDTHxHEIGHT] [--scale N] [--script FILE]
                                Render an offscreen snapshot
  --bench                       Run the renderer benchmark

--ctl --version reports the seyalctl package version.";

fn usage_error(message: impl std::fmt::Display) -> ! {
    eprintln!("seyal: {message}. See seyal --help.");
    std::process::exit(2);
}

pub(crate) fn run() {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>();
    let mut args = args.unwrap_or_else(|_| usage_error("arguments must be valid UTF-8"));
    #[cfg(target_os = "macos")]
    if args.first().is_some_and(|arg| {
        // Launch Services can supply its process serial number to a Finder launch.
        arg.strip_prefix("-psn_")
            .and_then(|serial| serial.split_once('_'))
            .is_some_and(|(high, low)| {
                [high, low]
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            })
    }) {
        args.remove(0);
    }
    let session = take_session(&mut args).unwrap_or_else(|error| usage_error(error));
    match args.as_slice() {
        [arg] if matches!(arg.as_str(), "--help" | "-h") => {
            println!("{USAGE}");
            #[cfg(feature = "embedded")]
            println!("\n{EMBEDDED_USAGE}");
            println!("\nExit status: 0 success, 2 invalid arguments or startup failure.");
            return;
        }
        [arg] if arg == "--version" => {
            if let Some(version) = update::Version::running() {
                println!("seyal {version}");
            } else {
                println!("seyal {} (package version)", env!("CARGO_PKG_VERSION"));
            }
            return;
        }
        _ => {}
    }
    let window_size = validate_args(&mut args).unwrap_or_else(|error| usage_error(error));
    // A service caps the allocator's arenas first, while this is the only thread; a window does
    // not change its allocator.
    #[cfg(feature = "embedded")]
    if args.iter().any(|a| a == "--service" || a == "--adopt") {
        seyal_core::platform::limit_allocator_arenas();
    }
    #[cfg(feature = "embedded")]
    seyal_core::redact::install_panic_hook();
    #[cfg(not(feature = "embedded"))]
    std::panic::set_hook(Box::new(|_| {
        eprintln!("panic: privacy configuration unavailable; payload and backtrace omitted");
    }));
    #[cfg(all(target_os = "macos", feature = "embedded"))]
    if let Err(error) = service::dispatch_bundle_role(&args) {
        eprintln!("service failed: {error}");
        std::process::exit(2);
    }
    #[cfg(feature = "embedded")]
    diagnostics::record_panics(match args.first().map(String::as_str) {
        Some("--service" | "--adopt") => "service",
        Some("--ctl") => "ctl",
        Some("--mcp") => "mcp",
        Some("--snapshot" | "--bench") => "tool",
        _ => "window",
    });
    #[cfg(feature = "embedded")]
    if args.first().is_some_and(|arg| arg == "--service") {
        if let Err(error) = service::run(session) {
            eprintln!("service failed: {error:#}");
            std::process::exit(2);
        }
        return;
    }
    #[cfg(feature = "embedded")]
    if args.first().is_some_and(|arg| arg == "--adopt") {
        let [_, handoff, public] = args.as_slice() else {
            eprintln!("service failed: --adopt needs a handoff socket and public service socket");
            std::process::exit(2);
        };
        if session.is_some() {
            eprintln!("service failed: --adopt cannot be combined with --session");
            std::process::exit(2);
        }
        if let Err(error) = service::adopt(
            std::path::PathBuf::from(handoff.as_str()),
            std::path::PathBuf::from(public.as_str()),
        ) {
            eprintln!("service failed: {error:#}");
            std::process::exit(2);
        }
        return;
    }
    if matches!(
        args.first().map(String::as_str),
        Some("--stop-all" | "session")
    ) && let Some(message) = seyal_client::channel::foreign_pane_refusal()
    {
        eprintln!("{message}");
        std::process::exit(2);
    }
    if args.first().is_some_and(|arg| arg == "--stop-all") {
        let stopped = service::stop_all().unwrap_or_else(|error| fatal("stop services", error));
        println!("{stopped} service(s) stopped");
        return;
    }
    if args.first().is_some_and(|arg| arg == "session") {
        std::process::exit(session_command(&args[1..]));
    }
    // The in-process modes need the embedded runtime; a client-only build has none of them.
    #[cfg(feature = "embedded")]
    {
        // `--ctl` and `--mcp` talk to the service of the named session.
        if session.is_some() && args.first().is_some_and(|a| a == "--ctl" || a == "--mcp") {
            use std::os::unix::process::CommandExt;
            let exe = std::env::current_exe().unwrap_or_else(|error| fatal("own path", error));
            let error = std::process::Command::new(exe)
                .args(&args)
                .env(
                    "SEYAL_SOCKET",
                    service::socket_for(session.as_deref(), service::SERVICE_PROTOCOL),
                )
                .exec();
            eprintln!("cannot start {}: {error}", args[0]);
            std::process::exit(2);
        }
        if args.first().is_some_and(|arg| arg == "--mcp") {
            let executable = std::env::current_exe().ok();
            if let Err(error) = seyal_core::integrations::mcp_stdio(executable) {
                eprintln!("MCP server failed: {error:#}");
                std::process::exit(2);
            }
            return;
        }
        if args.first().is_some_and(|arg| arg == "--ctl")
            && args.get(1).is_some_and(|arg| arg == update::ACTION)
        {
            let (value, ok) = update::ctl(&update::Http, args.get(2).map(String::as_str));
            println!(
                "{}",
                serde_json::to_string_pretty(&value).unwrap_or_default()
            );
            if !ok {
                std::process::exit(2);
            }
            return;
        }
        if args.first().is_some_and(|arg| arg == "--ctl") {
            if let Err(error) = seyal_core::seyalctl::run(args[1..].to_vec()) {
                eprintln!("seyalctl failed: {error:#}");
                std::process::exit(2);
            }
            return;
        }
        if args.first().is_some_and(|arg| arg == "--snapshot") {
            if let Err(err) = run_snapshot_cli(&args[1..]) {
                eprintln!("snapshot failed: {err}");
                std::process::exit(2);
            }
            return;
        }
        if args.iter().any(|a| a == "--bench") {
            if let Err(err) = run_bench() {
                eprintln!("benchmark failed: {err}");
                std::process::exit(2);
            }
            return;
        }
    }
    // Only the window writes the timeline; service, ctl and bench children inherit the variable.
    trace::init();
    macos_menu::disable_system_additions();
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .unwrap_or_else(|error| fatal("event loop", error));
    let proxy = event_loop.create_proxy();
    let mut app = if let Some(app) = local_app(&args, &proxy) {
        app
    } else {
        match connect_to_service(session.as_deref(), &proxy) {
            Ok(app) => app,
            Err(error) => {
                eprintln!("cannot reach the Seyal service: {error}");
                // A launch from Finder or the Dock has no terminal to read stderr.
                if !std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                    macos_menu::startup_failure_alert("Seyal could not start", &error);
                }
                std::process::exit(2);
            }
        }
    };
    if let Some(size) = window_size {
        app.initial_window_size = size;
    }
    app.config_note();
    if let Err(error) = event_loop.run_app(&mut app) {
        fatal("terminal window", error);
    }
}

/// `--local`: the window runs its own runtime, so shells end with it (for tests and benches).
#[cfg(feature = "embedded")]
fn local_app(args: &[String], proxy: &EventLoopProxy<UserEvent>) -> Option<App> {
    if !args.iter().any(|a| a == "--local") {
        return None;
    }
    // The service (or another window) may own the default state: `--local` then refuses instead
    // of writing the same files from a second process.
    let rt = match Runtime::try_with_default_state() {
        Ok(rt) => rt,
        Err(error) => fatal(
            "local runtime",
            format!(
                "{}; or set SEYAL_STATE_DIR to a separate directory",
                error.message
            ),
        ),
    };
    let _ = rt.call("config.reload_if_changed", json!({}));
    rt.start_config_watcher(Duration::from_secs(2));
    let capture_proxy = proxy.clone();
    if let Err(error) = register_screenshot(&rt, move |request| {
        capture_proxy
            .send_event(UserEvent::Screenshot(request))
            .map_err(|_| seyal_protocol::ErrorBody {
                code: "unavailable".into(),
                message: "terminal window has closed".into(),
            })
    }) {
        fatal("terminal screenshot action", error.message);
    }
    Some(App::with_runtime(Some(proxy.clone()), rt))
}

#[cfg(not(feature = "embedded"))]
fn local_app(_: &[String], _: &EventLoopProxy<UserEvent>) -> Option<App> {
    None
}

/// Reports a start-up failure the window cannot recover from and exits with status 2.
fn fatal(what: &str, error: impl std::fmt::Display) -> ! {
    eprintln!("seyal-term: {what} failed: {error}");
    std::process::exit(2);
}
/// The window as a client: finds or starts the service, follows its screens, and serves
/// `ui.screenshot` for it on a private socket.
pub(super) fn connect_to_service(
    session: Option<&str>,
    proxy: &EventLoopProxy<UserEvent>,
) -> Result<App, String> {
    let socket = service::ensure(session)?;
    // A compatible legacy service can still own the unmarked default profile.
    // Only service startup and actual diagnostic writes claim ownership.
    #[cfg(feature = "embedded")]
    Runtime::check_default_state_channel().map_err(|error| error.to_string())?;
    let wake = proxy.clone();
    let name = session.map(str::to_owned);
    let stopped = proxy.clone();
    let service_socket = socket.clone();
    let remote = backend::Remote::connect(
        socket.clone(),
        move || {
            if super::wake::SESSION_OUTPUT.arm() {
                let _ = wake.send_event(UserEvent::SessionOutput);
            }
        },
        move || {
            // A crashed service leaves its socket file behind and comes back, with the saved
            // layout and fresh shells. A stopped one removes it: give a restart a moment, then
            // the window has nothing to show.
            if service_socket.exists() {
                let _ = service::ensure(name.as_deref());
                return;
            }
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(100));
                if service_socket.exists() {
                    return;
                }
            }
            let _ = stopped.send_event(UserEvent::ServiceStopped);
        },
    );
    trace::mark("remote_connected");
    #[cfg_attr(
        not(feature = "embedded"),
        allow(unused_mut, reason = "only the embedded bridge sets the window link")
    )]
    let mut app = App::with_backend(Some(proxy.clone()), Backend::Remote(Arc::new(remote)));
    // The bridge serves `ui.screenshot` to the service, and reports this window to it.
    #[cfg(feature = "embedded")]
    {
        let bridge_rt = Runtime::new();
        let capture_proxy = proxy.clone();
        register_screenshot(&bridge_rt, move |request| {
            capture_proxy
                .send_event(UserEvent::Screenshot(request))
                .map_err(|_| seyal_protocol::ErrorBody {
                    code: "unavailable".into(),
                    message: "terminal window has closed".into(),
                })
        })
        .map_err(|e| e.message)?;
        let bridge = SnapshotSocket::start_private(bridge_rt)?;
        app.link = Some(WindowLink {
            reporter: windows::Reporter::start(socket, bridge.path.clone()),
            last: windows::WindowState::default(),
            _bridge: bridge,
        });
    }
    // Overlaps window and GPU start-up; `setup_layout` joins it.
    app.start_layout_bootstrap();
    Ok(app)
}
/// Removes `--session NAME` from `args`; the name must be usable in a file name.
pub(super) fn take_session(args: &mut Vec<String>) -> Result<Option<String>, String> {
    let Some(at) = args.iter().position(|a| a == "--session") else {
        return Ok(None);
    };
    let name = args.get(at + 1).cloned().ok_or("--session needs a name")?;
    if !service::valid_name(&name) {
        return Err("session names are 1-32 letters, digits, '-' or '_'".into());
    }
    args.drain(at..=at + 1);
    Ok(Some(name))
}

#[derive(Debug, PartialEq, Eq)]
enum LaunchError {
    RequiresEmbedded(String),
    UnexpectedArgument { argument: String, after: String },
    UnrecognizedArgument(String),
    WindowSize(&'static str),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RequiresEmbedded(flag) => write!(f, "{flag} requires an embedded build"),
            Self::UnexpectedArgument { argument, after } => {
                write!(f, "unexpected argument {argument:?} after {after}")
            }
            Self::UnrecognizedArgument(arg) => write!(f, "unrecognized argument {arg:?}"),
            Self::WindowSize(message) => f.write_str(message),
        }
    }
}

fn validate_args(args: &mut Vec<String>) -> Result<Option<(u32, u32)>, LaunchError> {
    match args.first().map(String::as_str) {
        Some(flag @ ("--service" | "--adopt" | "--mcp" | "--ctl" | "--snapshot"))
            if !cfg!(feature = "embedded") =>
        {
            return Err(LaunchError::RequiresEmbedded(flag.to_owned()));
        }
        // These commands already validate their own arguments.
        Some("session" | "--ctl" | "--snapshot" | "--adopt") => return Ok(None),
        Some(
            flag @ ("--service" | "--notify" | "--mcp" | "--stop-all" | "--help" | "-h"
            | "--version"),
        ) => {
            return if let Some(extra) = args.get(1) {
                Err(LaunchError::UnexpectedArgument {
                    argument: extra.clone(),
                    after: flag.to_owned(),
                })
            } else {
                Ok(None)
            };
        }
        _ => {}
    }
    let window_size = take_window_size(args).map_err(LaunchError::WindowSize)?;
    for arg in args {
        if !matches!(arg.as_str(), "--local" | "--bench") {
            return Err(LaunchError::UnrecognizedArgument(arg.clone()));
        }
        if !cfg!(feature = "embedded") {
            return Err(LaunchError::RequiresEmbedded(arg.clone()));
        }
    }
    Ok(window_size)
}

fn take_window_size(args: &mut Vec<String>) -> Result<Option<(u32, u32)>, &'static str> {
    let Some(index) = args.iter().position(|arg| arg == "--window-size") else {
        return Ok(None);
    };
    let dimensions = args
        .get(index + 1)
        .ok_or("--window-size needs WIDTHxHEIGHT")?;
    let (width, height) = dimensions
        .split_once('x')
        .ok_or("--window-size needs WIDTHxHEIGHT")?;
    let width = width
        .parse()
        .ok()
        .filter(|width| *width > 0)
        .ok_or("invalid width")?;
    let height = height
        .parse()
        .ok()
        .filter(|height| *height > 0)
        .ok_or("invalid height")?;
    args.drain(index..=index + 1);
    Ok(Some((width, height)))
}
/// `seyal-term session list` and `session start NAME`; returns the exit status.
pub(super) fn session_command(args: &[String]) -> i32 {
    match args {
        [cmd] if cmd == "list" => {
            for (name, state) in service::list() {
                println!("{name}\t{state}");
            }
            0
        }
        [cmd, name] if cmd == "start" => {
            match service::ensure(Some(name.as_str()).filter(|n| *n != "default")) {
                Ok(socket) => {
                    println!("{name}\trunning\t{}", socket.display());
                    0
                }
                Err(error) => {
                    eprintln!("cannot start session {name}: {error}");
                    2
                }
            }
        }
        _ => {
            eprintln!("usage: seyal-term session list | session start NAME");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notification_helper_command_line_passes_the_argument_check() {
        // The launcher's real arguments, and a bare start by macOS for a click.
        let mut real: Vec<String> = super::notify::handoff::HELPER_ARGS
            .map(str::to_owned)
            .to_vec();
        assert_eq!(validate_args(&mut real), Ok(None));
        assert_eq!(validate_args(&mut Vec::new()), Ok(None));
        let mut extra = vec!["--notify".to_owned(), "x".to_owned()];
        assert!(validate_args(&mut extra).is_err(), "nothing rides along");
    }

    #[test]
    fn window_launch_keeps_its_existing_options() {
        let mut empty = Vec::new();
        assert_eq!(validate_args(&mut empty), Ok(None));

        let mut named = ["--session", "workspace", "--window-size", "1200x800"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(take_session(&mut named), Ok(Some("workspace".into())));
        assert_eq!(validate_args(&mut named), Ok(Some((1200, 800))));
        assert!(named.is_empty());
        #[cfg(feature = "embedded")]
        {
            let mut local = ["--local", "--window-size", "640x480"]
                .map(str::to_owned)
                .to_vec();
            assert_eq!(validate_args(&mut local), Ok(Some((640, 480))));
            assert_eq!(local, ["--local"]);
            let mut bench = vec!["--bench".to_owned()];
            assert_eq!(validate_args(&mut bench), Ok(None));
            assert_eq!(bench, ["--bench"]);
        }
    }
}
