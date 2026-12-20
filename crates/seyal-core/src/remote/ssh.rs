//! ssh argument building, failure classification and the transport used by copy and bridge.
//! Nothing here interpolates into a shell except `remote::quote`d values.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::{path::Path, path::PathBuf, time::Duration};

use crate::remote::{Output, run};

use crate::remote::profile::Profile;

pub type R<T> = Result<T, String>;

/// The ssh program; `SEYAL_SSH` overrides it (tests and unusual installs).
pub fn program() -> String {
    resolved_program_path(&crate::remote::ssh_program())
        .to_string_lossy()
        .into_owned()
}

fn resolved_program_path(program: &str) -> PathBuf {
    let path = Path::new(program);
    let candidates: Vec<_> = if path.components().count() > 1 || path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        std::env::var_os("PATH")
            .map(|search_path| {
                std::env::split_paths(&search_path)
                    .map(|dir| dir.join(path))
                    .collect()
            })
            .unwrap_or_default()
    };
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .map(|candidate| candidate.canonicalize().unwrap_or(candidate))
        .unwrap_or_else(|| path.to_path_buf())
}

fn probe_fork_after_authentication(program: &Path) -> Result<bool, crate::proto::ErrorBody> {
    let mut command = crate::childenv::command(program);
    command.args([
        "-F",
        "/dev/null",
        "-G",
        "-o",
        "ForkAfterAuthentication=no",
        "--",
        "localhost",
    ]);
    let output =
        crate::childenv::run_output(command, Duration::from_secs(2), 64 * 1024).map_err(|_| {
            crate::runtime::err("remote_failed", "could not start the SSH capability probe")
        })?;
    if output.timed_out {
        return Err(crate::runtime::err("timeout", "timed out"));
    }
    if !output.complete {
        return Err(crate::runtime::err(
            "remote_failed",
            "SSH capability probe was inconclusive; retry the action",
        ));
    }
    if output.success() {
        return Ok(true);
    }
    let diagnostic = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    if diagnostic.contains("forkafterauthentication")
        && (diagnostic.contains("bad configuration option")
            || diagnostic.contains("unknown configuration option"))
    {
        return Ok(false);
    }
    Err(crate::runtime::err(
        "remote_failed",
        format!(
            "SSH capability probe exited with status {:?} without a definitive result; retry the action",
            output.code
        ),
    ))
}

/// Run once per authorized SSH action before taking any ranked runtime lock. Only a successful
/// probe or an explicit unsupported-option diagnostic is cached; transient failures remain retryable.
pub(crate) fn preflight_fork_after_authentication() -> Result<(), crate::proto::ErrorBody> {
    let program = PathBuf::from(program());
    preflight_fork_after_authentication_for(&program).map(|_| ())
}

fn preflight_fork_after_authentication_for(
    program: &Path,
) -> Result<bool, crate::proto::ErrorBody> {
    let cache = fork_after_authentication_cache();
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(supported) = cache.get(program) {
        return Ok(*supported);
    }
    let supported = probe_fork_after_authentication(program)?;
    cache.insert(program.to_path_buf(), supported);
    Ok(supported)
}

fn fork_after_authentication_cache() -> &'static Mutex<HashMap<PathBuf, bool>> {
    static SUPPORTED: OnceLock<Mutex<HashMap<PathBuf, bool>>> = OnceLock::new();
    SUPPORTED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_fork_after_authentication() -> bool {
    let program = PathBuf::from(program());
    fork_after_authentication_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&program)
        .copied()
        .unwrap_or(false)
}

fn add_fork_after_authentication_safeguard(args: &mut Vec<String>, supported: bool) {
    if supported {
        args.extend(["-o".into(), "ForkAfterAuthentication=no".into()]);
    }
}

pub(crate) fn fork_after_authentication_args() -> Vec<String> {
    let mut args = Vec::new();
    add_fork_after_authentication_safeguard(&mut args, cached_fork_after_authentication());
    args
}

/// The `[user@]host` destination.
pub fn destination(p: &Profile) -> String {
    match &p.user {
        Some(u) => format!("{u}@{}", p.host),
        None => p.host.clone(),
    }
}

/// Options shared by every ssh invocation for this profile. Always non-interactive: a missing
/// key or unknown host key fails fast instead of prompting, so there are no prompt loops.
pub fn base_args(p: &Profile, ctl: Option<&Path>, timeout_secs: u64) -> Vec<String> {
    base_args_for(p, ctl, timeout_secs, false)
}

/// Like `base_args`; `forwarding` is true only for the one request that asks the master for a
/// port or socket forward (or cancels one). Every other run clears every forwarding and X11 that
/// the user's ssh config or command line might carry: Seyal enables none by itself, and agent
/// forwarding only when the host profile opts in.
pub fn base_args_for(
    p: &Profile,
    ctl: Option<&Path>,
    timeout_secs: u64,
    forwarding: bool,
) -> Vec<String> {
    base_args_with_capability(
        p,
        ctl,
        timeout_secs,
        forwarding,
        cached_fork_after_authentication(),
    )
}

fn base_args_with_capability(
    p: &Profile,
    ctl: Option<&Path>,
    timeout_secs: u64,
    forwarding: bool,
    fork_after_authentication: bool,
) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    // The forward request goes to the already-running master by its control path: nothing in the
    // user's ssh config is needed, and `ssh -O forward` would ALSO request every `LocalForward`,
    // `RemoteForward` and `DynamicForward` that config names for the host (verified with OpenSSH
    // 10.5: the config's forward came up beside the requested one). `ClearAllForwardings` cannot
    // be used here (it clears the requested one too), so the config is not read at all.
    if forwarding {
        a.extend(["-F".into(), "/dev/null".into()]);
    }
    a.extend([
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        format!("ConnectTimeout={}", timeout_secs.clamp(1, 120)),
    ]);
    a.extend(profile_args_with_capability(
        p,
        forwarding,
        fork_after_authentication,
    ));
    if let Some(c) = ctl {
        a.extend(["-o".into(), format!("ControlPath={}", c.display())]);
    }
    a
}

/// The profile's own options: keepalive, port, identity, jump host, agent forwarding and the
/// hardening every run carries. Shared by the non-interactive runs and the interactive session,
/// so a saved host connects the same way in both.
fn profile_args(p: &Profile, forwarding: bool) -> Vec<String> {
    profile_args_with_capability(p, forwarding, cached_fork_after_authentication())
}

fn profile_args_with_capability(
    p: &Profile,
    forwarding: bool,
    fork_after_authentication: bool,
) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if let Some(k) = p.keepalive_secs.filter(|k| *k > 0) {
        a.extend(["-o".into(), format!("ServerAliveInterval={k}")]);
        a.extend(["-o".into(), "ServerAliveCountMax=3".into()]);
    }
    if let Some(port) = p.port {
        a.extend(["-p".into(), port.to_string()]);
    }
    if let Some(i) = &p.identity_file {
        a.extend([
            "-i".into(),
            i.clone(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
        ]);
    }
    if let Some(j) = &p.proxy_jump {
        a.extend(["-J".into(), j.clone()]);
    }
    // Explicit either way: user config can never turn agent forwarding on behind our back.
    a.push(if p.forward_agent { "-A" } else { "-a" }.into());
    // No X11, ever; and no config-defined port forwarding unless this is the forward request.
    a.extend(["-x".into(), "-o".into(), "ForwardX11=no".into()]);
    if !forwarding {
        a.extend(["-o".into(), "ClearAllForwardings=yes".into()]);
    }
    add_fork_after_authentication_safeguard(&mut a, fork_after_authentication);
    a
}

/// Options for Seyal's managed master. Only this command needs the foreground safeguard; ordinary
/// SSH commands and pane sessions reuse a master and must not probe the executable while building
/// their argv.
pub(crate) fn master_args(p: &Profile, ctl: &Path, timeout_secs: u64) -> Vec<String> {
    base_args(p, Some(ctl), timeout_secs)
}

/// `<base> <extra> -- dest`, ready to take a remote command or an `-O` request.
pub fn argv(p: &Profile, ctl: Option<&Path>, timeout_secs: u64, extra: &[&str]) -> Vec<String> {
    argv_for(p, ctl, timeout_secs, extra, false)
}

/// `argv` for an `-O forward` or `-O cancel` request (see `base_args_for`).
pub fn argv_forward(
    p: &Profile,
    ctl: Option<&Path>,
    timeout_secs: u64,
    extra: &[&str],
) -> Vec<String> {
    argv_for(p, ctl, timeout_secs, extra, true)
}

fn argv_for(
    p: &Profile,
    ctl: Option<&Path>,
    timeout_secs: u64,
    extra: &[&str],
    forwarding: bool,
) -> Vec<String> {
    let mut a = reuse_options(ctl);
    a.extend(base_args_for(p, None, timeout_secs, forwarding));
    a.extend(extra.iter().map(|s| s.to_string()));
    a.push("--".into());
    a.push(destination(p));
    a
}

/// Mux control commands must not inherit a user's `ForkAfterAuthentication` setting before they
/// connect to the owned control socket.
pub fn argv_control(p: &Profile, ctl: &Path, timeout_secs: u64, extra: &[&str]) -> Vec<String> {
    let mut args = reuse_options(Some(ctl));
    args.extend(["-F".into(), "/dev/null".into()]);
    args.extend(base_args_for(p, None, timeout_secs, false));
    args.extend(extra.iter().map(|s| s.to_string()));
    args.push("--".into());
    args.push(destination(p));
    args
}

/// Argv for an interactive shell on a saved host, run in a PTY. It carries the profile's port,
/// identity, jump host, keepalive and agent choice, and rides the managed connection when the
/// profile has one. Unlike `argv` it is not `BatchMode`: a person is at the terminal, so a
/// passphrase or an unknown host key can be answered there.
pub fn session_argv(p: &Profile, ctl: Option<&Path>) -> Vec<String> {
    let mut a = pane_prefix(ctl);
    a.extend(profile_args(p, false));
    a.push("--".into());
    a.push(destination(p));
    a
}

pub(crate) fn pane_prefix(ctl: Option<&Path>) -> Vec<String> {
    let mut a = vec![program(), "-tt".into()];
    a.extend(reuse_options(ctl));
    a
}

fn reuse_options(ctl: Option<&Path>) -> Vec<String> {
    let control = ctl.map_or_else(|| "none".into(), |path| path.display().to_string());
    vec![
        "-o".into(),
        "ControlMaster=no".into(),
        "-o".into(),
        "ControlPersist=no".into(),
        "-o".into(),
        format!("ControlPath={control}"),
    ]
}

/// Why an ssh run failed, in terms a person (or agent) can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    Auth,
    HostKey,
    Network,
    Timeout,
    /// The link went away while a request may have been in flight: what it did is unknown.
    Dropped,
    Other,
}

impl Fail {
    pub fn code(self) -> &'static str {
        match self {
            Fail::Auth => "auth_failed",
            Fail::HostKey => "host_key",
            Fail::Network => "network",
            Fail::Timeout => "timeout",
            Fail::Dropped => "connection_dropped",
            Fail::Other => "connect_failed",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Fail::Auth => {
                "authentication failed (no prompt was shown). Load the key (ssh-add) or fix the profile identity_file, then call host.connect with {force:true}"
            }
            Fail::HostKey => {
                "host key is unknown or changed. Verify the fingerprint out of band and update known_hosts yourself; nothing was trusted automatically"
            }
            Fail::Network => {
                "host unreachable (DNS, route or port). Safe to retry host.connect later"
            }
            Fail::Timeout => "timed out connecting. Safe to retry host.connect later",
            Fail::Dropped => {
                "the connection dropped while a request may have been running; its outcome is unknown and it was not retried"
            }
            Fail::Other => "ssh failed; see the message",
        }
    }
    /// Only connection attempts that cannot have changed anything are safe to repeat.
    pub fn retry_safe(self) -> bool {
        matches!(self, Fail::Network | Fail::Timeout)
    }
}

pub fn classify(stderr: &str) -> Fail {
    let s = stderr.to_ascii_lowercase();
    if s.contains("host key verification failed")
        || s.contains("remote host identification has changed")
        || s.contains("no matching host key")
    {
        Fail::HostKey
    } else if s.contains("permission denied")
        || s.contains("too many authentication failures")
        || s.contains("no supported authentication")
        || s.contains("authentication failed")
    {
        Fail::Auth
    } else if s.contains("kex_exchange_identification") || s.contains("connection closed by") {
        // Closed while connecting ("Connection closed by 1.2.3.4 port 22"): nothing was sent.
        Fail::Network
    } else if s.contains("broken pipe")
        || s.contains("client_loop")
        || s.contains("closed by remote host")
        || s.contains("connection reset")
        || s.contains("packet_write_wait")
    {
        Fail::Dropped
    } else if s.contains("timed out") || s.contains("timeout") {
        Fail::Timeout
    } else if s.contains("could not resolve")
        || s.contains("connection refused")
        || s.contains("no route to host")
        || s.contains("network is unreachable")
    {
        Fail::Network
    } else {
        Fail::Other
    }
}

/// Runs shell commands somewhere: over ssh, or (tests) locally.
pub trait Transport {
    fn run(&self, command: &str, input: Option<&[u8]>, timeout: Duration) -> R<Output>;
}

pub struct SshTransport {
    pub args: Vec<String>,
}

impl Transport for SshTransport {
    fn run(&self, command: &str, input: Option<&[u8]>, timeout: Duration) -> R<Output> {
        let mut c = crate::childenv::command(program());
        c.args(&self.args).arg(command);
        run(c, input, timeout)
    }
}

/// Runs the command with a local `sh -c`. Lets the copy logic be tested against real shell
/// tools without an ssh server.
pub struct LocalTransport;

impl Transport for LocalTransport {
    fn run(&self, command: &str, input: Option<&[u8]>, timeout: Duration) -> R<Output> {
        let mut c = crate::childenv::command("sh");
        c.arg("-c").arg(command);
        run(c, input, timeout)
    }
}

/// Ok only if the command exited 0; otherwise the remote's own message.
pub fn ok(o: Output, what: &str) -> R<Output> {
    if o.status == Some(0) {
        Ok(o)
    } else if o.stderr.is_empty() {
        Err(match o.status {
            Some(code) => format!("{what} failed (exit {code})"),
            None => format!("{what} failed (no exit status: killed or timed out)"),
        })
    } else {
        Err(o.stderr)
    }
}

/// Reads stdin and prints its sha256 (hex), with whichever tool exists.
pub const SHA_CMD: &str = "{ sha256sum 2>/dev/null || shasum -a 256 2>/dev/null; } | cut -d' ' -f1";

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn prof() -> Profile {
        Profile {
            id: "h1".into(),
            label: "box".into(),
            host: "example.com".into(),
            user: Some("me".into()),
            port: Some(2222),
            identity_file: Some("/home/me/.ssh/id".into()),
            proxy_jump: None,
            forward_agent: false,
            keepalive_secs: Some(20),
            managed_control: true,
        }
    }

    #[test]
    fn argv_is_non_interactive_explicit_and_ends_with_destination() {
        let a = argv(
            &prof(),
            Some(Path::new("/tmp/c/h1.sock")),
            7,
            &["-O", "check"],
        );
        let j = a.join(" ");
        assert!(j.contains("BatchMode=yes") && j.contains("ConnectTimeout=7"));
        assert!(j.contains("ServerAliveInterval=20") && j.contains("-p 2222"));
        assert!(j.contains("IdentitiesOnly=yes") && j.contains("ControlPath=/tmp/c/h1.sock"));
        assert!(a.contains(&"-a".to_string()) && !a.contains(&"-A".to_string()));
        assert_eq!(&a[a.len() - 2..], ["--", "me@example.com"]);
        let mut p = prof();
        p.forward_agent = true;
        p.keepalive_secs = None;
        let a = argv(&p, None, 5, &[]);
        assert!(a.contains(&"-A".to_string()));
        assert!(
            !a.join(" ").contains("ServerAlive"),
            "user keepalive config is respected"
        );
    }

    #[test]
    fn a_session_carries_the_profile_and_stays_interactive() {
        let a = session_argv(&prof(), Some(Path::new("/tmp/c/h1.sock")));
        let j = a.join(" ");
        assert!(
            a.contains(&"-tt".to_string()) && !j.contains("BatchMode"),
            "{j}"
        );
        assert!(
            j.contains("-p 2222") && j.contains("IdentitiesOnly=yes"),
            "{j}"
        );
        assert!(j.contains("ControlPath=/tmp/c/h1.sock") && j.contains("ClearAllForwardings=yes"));
        assert_eq!(&a[a.len() - 2..], ["--", "me@example.com"]);
    }

    #[test]
    fn the_optional_fork_safeguard_is_used_only_when_the_client_accepts_it() {
        let dir = std::env::temp_dir().join(format!("seyal-ssh-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let supported_path = dir.join("supported");
        let unsupported_path = dir.join("unsupported");
        std::fs::write(
            &supported_path,
            "#!/bin/sh\ncase \"$*\" in *'-F /dev/null -G -o ForkAfterAuthentication=no -- localhost'*) printf 'forkafterauthentication no\\n'; exit 0;; esac\nexit 1\n",
        )
        .unwrap();
        std::fs::write(
            &unsupported_path,
            "#!/bin/sh\ncase \"$*\" in *'-F /dev/null -G -o ForkAfterAuthentication=no -- localhost'*) echo 'Bad configuration option: ForkAfterAuthentication' >&2; exit 255;; esac\nexit 0\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        for path in [&supported_path, &unsupported_path] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let supported = preflight_fork_after_authentication_for(&supported_path).unwrap();
        let unsupported = preflight_fork_after_authentication_for(&unsupported_path).unwrap();
        assert!(supported);
        assert!(!unsupported);
        let mut args = Vec::new();
        add_fork_after_authentication_safeguard(&mut args, supported);
        assert_eq!(args, ["-o", "ForkAfterAuthentication=no"]);
        args.clear();
        add_fork_after_authentication_safeguard(&mut args, unsupported);
        assert!(args.is_empty());
        let _ = std::fs::remove_file(supported_path);
        let _ = std::fs::remove_file(unsupported_path);
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn an_inconclusive_probe_is_not_cached_as_unsupported() {
        let dir = std::env::temp_dir().join(format!("seyal-ssh-retry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("ssh");
        std::fs::write(
            &program,
            "#!/bin/sh\ncase \"$*\" in *' -G '*) echo transient >&2; exit 1;; esac\nexit 1\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(preflight_fork_after_authentication_for(&program).is_err());
        std::fs::write(
            &program,
            "#!/bin/sh\ncase \"$*\" in *' -G '*) printf 'forkafterauthentication no\\n'; exit 0;; esac\nexit 1\n",
        )
        .unwrap();
        assert_eq!(preflight_fork_after_authentication_for(&program), Ok(true));
        let _ = std::fs::remove_file(program);
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn ssh_argument_vectors_have_well_formed_options_and_one_capability_override() {
        let profile = prof();
        let mut master = base_args(&profile, Some(Path::new("/tmp/ssh.sock")), 5);
        add_fork_after_authentication_safeguard(&mut master, true);
        master.extend([
            "-o".into(),
            "ControlMaster=yes".into(),
            "-o".into(),
            "ControlPersist=no".into(),
            "-o".into(),
            "LogLevel=ERROR".into(),
            "-N".into(),
            "--".into(),
            destination(&profile),
        ]);
        let vectors = [
            argv(&profile, Some(Path::new("/tmp/ssh.sock")), 5, &["whoami"]),
            argv_forward(
                &profile,
                Some(Path::new("/tmp/ssh.sock")),
                5,
                &["-O", "forward", "-L", "127.0.0.1:1:127.0.0.1:22"],
            ),
            argv_control(&profile, Path::new("/tmp/ssh.sock"), 5, &["-O", "check"]),
            session_argv(&profile, Some(Path::new("/tmp/ssh.sock"))),
            master,
        ];
        for args in vectors {
            for (index, arg) in args.iter().enumerate() {
                if arg == "-o" {
                    let value = args.get(index + 1).expect("-o must have a value");
                    assert!(
                        value.contains('='),
                        "-o must be followed by key=value: {args:?}"
                    );
                    assert_ne!(value, "-o", "consecutive -o arguments: {args:?}");
                }
            }
            assert!(
                args.iter()
                    .filter(|arg| arg.as_str() == "ForkAfterAuthentication=no")
                    .count()
                    <= 1,
                "the capability option must appear at most once: {args:?}"
            );
        }

        let mut supported_reuse = base_args(&profile, Some(Path::new("/tmp/ssh.sock")), 5);
        add_fork_after_authentication_safeguard(&mut supported_reuse, true);
        assert_eq!(
            supported_reuse
                .iter()
                .filter(|arg| arg.as_str() == "ForkAfterAuthentication=no")
                .count(),
            1
        );
        let mut unsupported = base_args(&profile, Some(Path::new("/tmp/ssh.sock")), 5);
        add_fork_after_authentication_safeguard(&mut unsupported, false);
        assert!(
            unsupported
                .iter()
                .all(|arg| arg != "ForkAfterAuthentication=no")
        );
        let control = argv_control(&profile, Path::new("/tmp/ssh.sock"), 5, &["-O", "exit"]);
        assert!(
            control
                .windows(2)
                .any(|pair| pair[0] == "-F" && pair[1] == "/dev/null")
        );
    }

    #[test]
    fn failures_are_classified() {
        assert_eq!(classify("me@h: Permission denied (publickey)."), Fail::Auth);
        assert_eq!(classify("Host key verification failed."), Fail::HostKey);
        assert_eq!(
            classify("ssh: Could not resolve hostname x: nodename nor servname"),
            Fail::Network
        );
        assert_eq!(
            classify("ssh: connect to host h port 22: Connection refused"),
            Fail::Network
        );
        assert_eq!(
            classify("Connection timed out during banner exchange"),
            Fail::Timeout
        );
        assert_eq!(
            classify("client_loop: send disconnect: Broken pipe"),
            Fail::Dropped
        );
        assert_eq!(classify("Connection reset by peer"), Fail::Dropped);
        assert_eq!(
            classify("Connection to h closed by remote host."),
            Fail::Dropped
        );
        // A close while connecting sent nothing: safe to try again, and not "dropped".
        assert_eq!(
            classify("kex_exchange_identification: Connection closed by remote host"),
            Fail::Network
        );
        assert_eq!(
            classify("Connection closed by 10.0.0.1 port 22"),
            Fail::Network
        );
        assert!(
            !Fail::Dropped.retry_safe(),
            "a dropped link is never safe to blindly repeat"
        );
        assert_eq!(classify("something odd"), Fail::Other);
        assert!(Fail::Network.retry_safe() && !Fail::Auth.retry_safe());
    }
}
