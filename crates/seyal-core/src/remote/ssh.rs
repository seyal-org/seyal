//! ssh argument building, failure classification and the transport used by copy and bridge.
//! Nothing here interpolates into a shell except `remote::quote`d values.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::{path::Path, path::PathBuf, time::Duration};

use crate::remote::{Output, run};

use crate::remote::profile::Profile;

pub type R<T> = Result<T, String>;

/// The ssh program; `SEYAL_SSH` overrides it (tests and unusual installs).
pub fn program() -> String {
    CURRENT_INVOCATION
        .with(|current| {
            current
                .borrow()
                .as_ref()
                .map(|(program, _)| program.clone())
        })
        .unwrap_or_else(|| {
            resolved_program_path(&crate::remote::ssh_program())
                .to_string_lossy()
                .into_owned()
        })
}

thread_local! {
    static CURRENT_INVOCATION: std::cell::RefCell<Option<(String, Option<bool>)>> = const { std::cell::RefCell::new(None) };
}

pub(crate) struct InvocationGuard(Option<(String, Option<bool>)>);

impl Drop for InvocationGuard {
    fn drop(&mut self) {
        CURRENT_INVOCATION.with(|current| *current.borrow_mut() = self.0.take());
    }
}

pub(crate) fn invocation(probe: bool) -> Result<InvocationGuard, crate::proto::ErrorBody> {
    let program = resolved_program_path(&crate::remote::ssh_program());
    invocation_for(&program, probe)
}

fn invocation_for(program: &Path, probe: bool) -> Result<InvocationGuard, crate::proto::ErrorBody> {
    let capability = if probe {
        let mut stable = None;
        for _ in 0..3 {
            let before = identity(program)?;
            let supported = probe_cached(program)?;
            if identity(program)? == before {
                stable = Some(supported);
                break;
            }
        }
        Some(stable.ok_or_else(|| {
            crate::runtime::err(
                "remote_failed",
                "SSH executable changed during capability probing; retry the action",
            )
        })?)
    } else {
        None
    };
    let program = program.to_string_lossy().into_owned();
    let previous =
        CURRENT_INVOCATION.with(|current| current.borrow_mut().replace((program, capability)));
    Ok(InvocationGuard(previous))
}

fn invocation_capability() -> bool {
    CURRENT_INVOCATION.with(|current| {
        current
            .borrow()
            .as_ref()
            .and_then(|(_, capability)| *capability)
            .unwrap_or(false)
    })
}

fn invocation_or_cached_capability() -> bool {
    let active = CURRENT_INVOCATION.with(|current| current.borrow().is_some());
    if active {
        invocation_capability()
    } else {
        false
    }
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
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
    select_executable(path, candidates)
}

fn select_executable(original: &Path, candidates: Vec<PathBuf>) -> PathBuf {
    candidates
        .into_iter()
        .find(|candidate| executable(candidate))
        .unwrap_or_else(|| original.to_path_buf())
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
    let output = crate::childenv::run_output(command, Duration::from_secs(2), 64 * 1024).map_err(
        |error| {
            crate::runtime::err(
                "remote_failed",
                format!(
                    "could not start SSH capability probe for {}: {error}",
                    program.display()
                ),
            )
        },
    )?;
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ExecutableIdentity {
    path: PathBuf,
    link_dev: u64,
    link_ino: u64,
    dev: u64,
    ino: u64,
    len: u64,
    sec: i64,
    nsec: i64,
}

fn identity(path: &Path) -> Result<ExecutableIdentity, crate::proto::ErrorBody> {
    use std::os::unix::fs::MetadataExt;
    let link = path.symlink_metadata().map_err(|error| {
        crate::runtime::err(
            "remote_failed",
            format!(
                "could not inspect SSH executable {}: {error}",
                path.display()
            ),
        )
    })?;
    let metadata = path.metadata().map_err(|error| {
        crate::runtime::err(
            "remote_failed",
            format!(
                "could not inspect SSH executable {}: {error}",
                path.display()
            ),
        )
    })?;
    Ok(ExecutableIdentity {
        path: path.to_path_buf(),
        link_dev: link.dev(),
        link_ino: link.ino(),
        dev: metadata.dev(),
        ino: metadata.ino(),
        len: metadata.len(),
        sec: metadata.mtime(),
        nsec: metadata.mtime_nsec(),
    })
}

type ProbeSlot = Arc<(
    Mutex<Option<Result<bool, crate::proto::ErrorBody>>>,
    Condvar,
)>;
fn probe_cache() -> &'static Mutex<HashMap<ExecutableIdentity, ProbeSlot>> {
    static CACHE: OnceLock<Mutex<HashMap<ExecutableIdentity, ProbeSlot>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn probe_cached(program: &Path) -> Result<bool, crate::proto::ErrorBody> {
    let key = identity(program)?;
    let (slot, owner) = {
        let mut cache = probe_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = cache.get(&key) {
            (slot.clone(), false)
        } else {
            cache.retain(|cached, _| cached.path != key.path);
            let slot = Arc::new((Mutex::new(None), Condvar::new()));
            cache.insert(key.clone(), slot.clone());
            (slot, true)
        }
    };
    if owner {
        let result = probe_fork_after_authentication(program);
        let (lock, ready) = &*slot;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result.clone());
        ready.notify_all();
        if result.is_err() {
            let mut cache = probe_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if cache
                .get(&key)
                .is_some_and(|current| Arc::ptr_eq(current, &slot))
            {
                cache.remove(&key);
            }
        }
        result
    } else {
        let (lock, ready) = &*slot;
        let mut result = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while result.is_none() {
            result = ready
                .wait(result)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        result.as_ref().cloned().ok_or_else(|| {
            crate::runtime::err(
                "remote_failed",
                "SSH capability probe was inconclusive; retry the action",
            )
        })?
    }
}

fn add_fork_after_authentication_safeguard(args: &mut Vec<String>, supported: bool) {
    if supported {
        args.extend(["-o".into(), "ForkAfterAuthentication=no".into()]);
    }
}

pub(crate) fn fork_after_authentication_args() -> Vec<String> {
    let mut args = Vec::new();
    add_fork_after_authentication_safeguard(&mut args, invocation_or_cached_capability());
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
        invocation_or_cached_capability(),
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
    profile_args_with_capability(p, forwarding, invocation_or_cached_capability())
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
        a.extend([
            "-o".into(),
            format!(
                "ProxyCommand={}",
                proxy_jump_command(&program(), j, fork_after_authentication)
            ),
        ]);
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

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn proxy_jump_command(program: &str, jump: &str, fork_after_authentication: bool) -> String {
    let mut previous: Option<String> = None;
    for host in jump
        .split(',')
        .map(str::trim)
        .filter(|host| !host.is_empty())
    {
        let mut words = vec![
            shell_quote(program),
            "-o".into(),
            shell_quote("ControlMaster=no"),
            "-o".into(),
            shell_quote("ControlPersist=no"),
            "-o".into(),
            shell_quote("ControlPath=none"),
        ];
        if fork_after_authentication {
            words.extend(["-o".into(), shell_quote("ForkAfterAuthentication=no")]);
        }
        if let Some(proxy) = previous {
            words.extend([
                "-o".into(),
                shell_quote(&format!("ProxyCommand={}", proxy.replace('%', "%%"))),
            ]);
        }
        words.extend(["-W".into(), shell_quote("[%h]:%p"), shell_quote(host)]);
        previous = Some(words.join(" "));
    }
    format!("exec {}", previous.unwrap_or_else(|| shell_quote(program)))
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
    pub program: String,
    pub args: Vec<String>,
}

impl Transport for SshTransport {
    fn run(&self, command: &str, input: Option<&[u8]>, timeout: Duration) -> R<Output> {
        let mut c = crate::childenv::command(&self.program);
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
        let supported = probe_cached(&supported_path).unwrap();
        let unsupported = probe_cached(&unsupported_path).unwrap();
        assert!(supported);
        assert!(!unsupported);
        let mut args = Vec::new();
        add_fork_after_authentication_safeguard(&mut args, supported);
        assert_eq!(args, ["-o", "ForkAfterAuthentication=no"]);
        args.clear();
        add_fork_after_authentication_safeguard(&mut args, unsupported);
        assert!(args.is_empty());
        let _ = crate::test_support::remove_own(&dir);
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
        assert!(probe_cached(&program).is_err());
        std::fs::write(
            &program,
            "#!/bin/sh\ncase \"$*\" in *' -G '*) printf 'forkafterauthentication no\\n'; exit 0;; esac\nexit 1\n",
        )
        .unwrap();
        assert_eq!(probe_cached(&program), Ok(true));
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn replacing_the_ssh_executable_invalidates_its_cached_capability() {
        let dir = std::env::temp_dir().join(format!("seyal-ssh-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("ssh-wrapper");
        let replacement = dir.join("ssh-wrapper.new");
        std::fs::write(
            &program,
            "#!/bin/sh\ncase \"$*\" in *ForkAfterAuthentication*) echo 'Bad configuration option: ForkAfterAuthentication' >&2; exit 255;; esac\nexit 1\n",
        )
        .unwrap();
        std::fs::write(
            &replacement,
            "#!/bin/sh\ncase \"$*\" in *' -G '*) printf 'forkafterauthentication no\\n'; exit 0;; esac\nexit 1\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        for path in [&program, &replacement] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert_eq!(probe_cached(&program), Ok(false));
        std::fs::rename(&replacement, &program).unwrap();
        assert_eq!(probe_cached(&program), Ok(true));
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn proxy_jump_helpers_are_foreground_and_do_not_open_managed_masters() {
        let profile = Profile {
            proxy_jump: Some("jump.example,second.example".into()),
            ..prof()
        };
        let args = profile_args_with_capability(&profile, false, true);
        let command = args
            .iter()
            .find(|arg| arg.starts_with("ProxyCommand="))
            .unwrap();
        assert!(!args.contains(&"-J".to_string()));
        assert!(
            command.contains("ControlMaster=no")
                && command.contains("ControlPersist=no")
                && command.contains("ControlPath=none")
        );
        assert!(
            command.matches("ForkAfterAuthentication=no").count() == 2,
            "{command}"
        );
        assert!(command.contains("-W '[%h]:%p'"), "{command}");
        assert!(
            command.contains("%%h"),
            "nested target tokens must survive the outer SSH expansion: {command}"
        );
        assert!(command.contains("jump.example") && command.contains("second.example"));
    }

    #[test]
    fn an_inconclusive_wrapper_does_not_block_a_probe_exempt_mux_invocation() {
        let dir =
            std::env::temp_dir().join(format!("seyal-ssh-mux-no-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("ssh-wrapper");
        let log = dir.join("probe-log");
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho called >> '{}'\nexit 1\n", log.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _invocation = invocation_for(&program, false).unwrap();
        assert!(
            !log.exists(),
            "mux invocation unexpectedly ran the inconclusive -G wrapper"
        );
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn concurrent_capability_checks_share_one_in_flight_probe() {
        let dir =
            std::env::temp_dir().join(format!("seyal-ssh-single-flight-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("ssh-wrapper");
        let count = dir.join("count");
        std::fs::write(&program, format!("#!/bin/sh\ncase \"$*\" in *' -G '*) echo probe >> '{}'; sleep 0.2; printf 'forkafterauthentication no\\n'; exit 0;; esac\nexit 1\n", count.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let left = program.clone();
        let right = program.clone();
        let a = std::thread::spawn(move || probe_cached(&left));
        let b = std::thread::spawn(move || probe_cached(&right));
        assert_eq!(a.join().unwrap(), Ok(true));
        assert_eq!(b.join().unwrap(), Ok(true));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn executable_lookup_skips_non_executable_path_entries_and_keeps_wrapper_name() {
        let dir = std::env::temp_dir().join(format!("seyal-ssh-path-{}", std::process::id()));
        let first = dir.join("first");
        let second = dir.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let masked = first.join("ssh");
        let real = second.join("ssh-real");
        let wrapper = second.join("wrapper-name");
        std::fs::write(&masked, "not executable").unwrap();
        std::fs::write(&real, "#!/bin/sh\nexit 0\n").unwrap();
        std::os::unix::fs::symlink(&real, &wrapper).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            select_executable(Path::new("ssh"), vec![masked, real.clone()]),
            real
        );
        assert_eq!(select_executable(&wrapper, vec![wrapper.clone()]), wrapper);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn probe_start_failures_name_the_selected_executable_and_os_error() {
        let path = std::env::temp_dir()
            .join(format!("seyal-no-such-ssh-{}", std::process::id()))
            .join("wrapper");
        let failure = probe_fork_after_authentication(&path).unwrap_err();
        assert!(
            failure.message.contains(&path.display().to_string()),
            "{failure}"
        );
        assert!(
            failure
                .message
                .to_ascii_lowercase()
                .contains("no such file"),
            "{failure}"
        );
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
