//! ssh argument building, failure classification and the transport used by copy and bridge.
//! Nothing here interpolates into a shell except `remote::quote`d values.

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use crate::remote::{Output, run};

use crate::remote::profile::Profile;

pub type R<T> = Result<T, String>;

/// The ssh program; `SEYAL_SSH` overrides it (tests and unusual installs).
pub fn program() -> String {
    // census: helper
    crate::remote::ssh_program()
}

/// The `[user@]host` destination; an imported host uses its ssh config alias instead of `host`,
/// so the user's config for that alias keeps applying.
pub fn destination(p: &Profile) -> String {
    let target = p.ssh_alias.as_deref().unwrap_or(&p.host);
    match &p.user {
        Some(u) => format!("{u}@{target}"),
        None => target.to_string(),
    }
}

/// `-F <file>` when the host came from a config file other than the user's default one (which
/// ssh reads by itself, together with the system-wide config that `-F` would skip).
pub(super) fn config_args(p: &Profile) -> Vec<String> {
    match (&p.ssh_alias, &p.source) {
        (Some(_), Some(src)) if !crate::remote::ssh_config::is_default_config(src) => {
            vec!["-F".into(), src.clone()]
        }
        _ => Vec::new(),
    }
}

/// Interactive PTY argv for a saved profile. These stay as argv items and deliberately omit
/// BatchMode, host-key overrides and managed ControlMaster settings so native ssh prompting and
/// the user's config remain in effect.
pub fn pane_argv(p: &Profile) -> Vec<String> {
    let mut argv = vec![program(), "-tt".into()];
    argv.extend(config_args(p));
    if let Some(port) = p.port {
        argv.extend(["-p".into(), port.to_string()]);
    }
    if let Some(identity) = &p.identity_file {
        argv.extend(["-i".into(), identity.clone()]);
    }
    if p.identities_only {
        argv.extend(["-o".into(), "IdentitiesOnly=yes".into()]);
    }
    if let Some(jump) = &p.proxy_jump {
        argv.extend(["-J".into(), jump.clone()]);
    }
    // The saved profile is the explicit forwarding choice for this pane, so it wins over
    // ForwardAgent in the user's SSH config. Other applicable SSH config remains in effect.
    argv.push(if p.forward_agent { "-A" } else { "-a" }.into());
    if let Some(keepalive) = p.keepalive_secs {
        argv.extend(["-o".into(), format!("ServerAliveInterval={keepalive}")]);
    }
    argv.extend(["--".into(), destination(p)]);
    argv
}

/// `ssh -G` arguments (after the program) for a profile: the profile's own authentication and
/// route options, so the printed configuration is what a pane from this profile would use. `-G`
/// only evaluates the local ssh config and prints it; it connects to nothing.
pub fn config_argv(p: &Profile) -> Vec<String> {
    let mut argv = vec!["-G".to_string()];
    argv.extend(config_args(p));
    if let Some(port) = p.port {
        argv.extend(["-p".into(), port.to_string()]);
    }
    if let Some(identity) = &p.identity_file {
        argv.extend(["-i".into(), identity.clone()]);
    }
    if p.identities_only {
        argv.extend(["-o".into(), "IdentitiesOnly=yes".into()]);
    }
    if let Some(jump) = &p.proxy_jump {
        argv.extend(["-J".into(), jump.clone()]);
    }
    argv.extend(["--".into(), destination(p)]);
    argv
}

/// Options shared by every ssh invocation for this profile. Always non-interactive: a missing
/// key or unknown host key fails fast instead of prompting, so there are no prompt loops.
pub fn base_args(p: &Profile, ctl: Option<&Path>, timeout_secs: u64) -> Vec<String> {
    base_args_for(p, ctl, timeout_secs, false)
}

/// `-O check` on a control path Seyal holds: no config is read, so nothing of it runs (a
/// `Match exec` of it would, each time a list is opened).
pub(super) fn argv_check(p: &Profile, ctl: &Path, timeout_secs: u64) -> Vec<String> {
    let mut argv = argv(p, Some(ctl), timeout_secs, &["-O", "check"]);
    argv.splice(..config_args(p).len(), ["-F".into(), "/dev/null".into()]);
    argv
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
    let mut a: Vec<String> = Vec::new();
    // The forward request goes to the already-running master by its control path: nothing in the
    // user's ssh config is needed, and `ssh -O forward` would ALSO request every `LocalForward`,
    // `RemoteForward` and `DynamicForward` that config names for the host (verified with OpenSSH
    // 10.5: the config's forward came up beside the requested one). `ClearAllForwardings` cannot
    // be used here (it clears the requested one too), so the config is not read at all.
    if forwarding {
        a.extend(["-F".into(), "/dev/null".into()]);
    } else {
        a.extend(config_args(p));
    }
    a.extend([
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        format!("ConnectTimeout={}", timeout_secs.clamp(1, 120)),
    ]);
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
    } else if p.identities_only {
        a.extend(["-o".into(), "IdentitiesOnly=yes".into()]);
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
    if let Some(c) = ctl {
        a.extend(["-o".into(), format!("ControlPath={}", c.display())]);
        // Only the connect step makes a master (it passes `ControlMaster=yes` before these); a
        // user's `ControlMaster auto` must not let an ordinary run start one that outlives us.
        a.extend(["-o".into(), "ControlMaster=no".into()]);
    }
    a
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
    let mut a = base_args_for(p, ctl, timeout_secs, forwarding);
    a.extend(extra.iter().map(|s| s.to_string()));
    a.push("--".into());
    a.push(destination(p));
    a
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
    args: Vec<String>,
    link_failed: AtomicBool,
}

impl SshTransport {
    pub fn new(args: Vec<String>) -> Self {
        Self {
            args,
            link_failed: AtomicBool::new(false),
        }
    }

    /// Whether ssh itself failed the last time (exit 255). Only then does an error speak of the
    /// connection: a command there may say "Permission denied" about a file.
    pub fn link_failed(&self) -> bool {
        self.link_failed.load(Ordering::SeqCst)
    }

    fn note(&self, status: Option<i32>) {
        self.link_failed
            .store(status == Some(255), Ordering::SeqCst);
    }
}

impl Transport for SshTransport {
    fn run(&self, command: &str, input: Option<&[u8]>, timeout: Duration) -> R<Output> {
        // census: helper (SshTransport: its callers carry the action)
        let mut c = crate::childenv::command(program());
        c.args(&self.args).arg(command);
        let res = run(c, input, timeout);
        self.note(res.as_ref().ok().and_then(|o| o.status));
        res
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

/// Prefix [`ok`] puts on an error the remote command itself reported (a non-zero exit other than
/// ssh's own 255), so a caller can tell a remote-side failure (a filesystem permission error, a
/// missing path) from an ssh transport failure and never block the host as if its credentials had
/// failed. `host.copy_*` strips it before the message is shown.
pub const REMOTE_FAIL: &str = "[remote] ";

/// Ok only if the command exited 0; otherwise the remote's own message. ssh's own failure is exit
/// 255 (or no exit status when it was killed or timed out); any other non-zero status is the
/// remote command's own exit, so its message is tagged [`REMOTE_FAIL`] to keep it from being
/// mistaken for an ssh authentication or host-key failure.
pub fn ok(o: Output, what: &str) -> R<Output> {
    if o.status == Some(0) {
        return Ok(o);
    }
    let remote = matches!(o.status, Some(code) if code != 255);
    let body = if o.stderr.is_empty() {
        match o.status {
            Some(code) => format!("{what} failed (exit {code})"),
            None => format!("{what} failed (no exit status: killed or timed out)"),
        }
    } else {
        o.stderr
    };
    Err(if remote {
        format!("{REMOTE_FAIL}{body}")
    } else {
        body
    })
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
            uid: String::new(),
            extra: Default::default(),
            ssh_alias: None,
            source: None,
            ..Profile::default()
        }
    }

    #[test]
    fn only_a_failure_of_ssh_itself_speaks_of_the_link() {
        let t = SshTransport::new(vec![]);
        let after = |status| {
            t.note(status);
            t.link_failed()
        };
        assert!(!after(Some(1)), "a command there could not write its file");
        assert!(after(Some(255)), "ssh could not sign in");
        assert!(!after(None), "it was stopped: the last run counts");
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
        assert!(
            a.windows(2).any(|w| w == ["-o", "ControlMaster=no"]),
            "ordinary runs never become a master (EXT-04)"
        );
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
    fn saved_host_pane_argv_keeps_options_separate_and_allows_native_config() {
        let mut p = prof();
        p.proxy_jump = Some("jump@example.net".into());
        p.forward_agent = true;
        p.identity_file = Some("/tmp/key with spaces".into());
        let a = pane_argv(&p);
        assert!(a.windows(2).any(|x| x == ["-p", "2222"]));
        assert!(a.windows(2).any(|x| x == ["-i", "/tmp/key with spaces"]));
        assert!(a.windows(2).any(|x| x == ["-J", "jump@example.net"]));
        assert!(a.contains(&"-A".into()));
        assert!(a.iter().any(|x| x == "ServerAliveInterval=20"));
        assert_eq!(&a[a.len() - 2..], ["--", "me@example.com"]);
        assert!(
            !a.iter()
                .any(|x| x == "BatchMode=yes" || x.contains("StrictHostKeyChecking"))
        );

        p.forward_agent = false;
        let a = pane_argv(&p);
        assert!(a.contains(&"-a".into()));
        assert!(!a.contains(&"-A".into()));
    }

    #[test]
    fn an_imported_host_connects_by_alias_with_only_its_overrides() {
        let mut p = prof();
        p.user = None;
        p.port = None;
        p.identity_file = None;
        p.keepalive_secs = None;
        p.ssh_alias = Some("web".into());
        p.source = Some("/elsewhere/ssh_config".into());
        let a = pane_argv(&p);
        assert!(a.windows(2).any(|x| x == ["-F", "/elsewhere/ssh_config"]));
        assert!(
            !a.iter()
                .any(|x| x == "-p" || x == "-i" || x == "-J" || x.starts_with("ServerAlive"))
        );
        assert_eq!(&a[a.len() - 2..], ["--", "web"]);
        let a = argv(&p, None, 5, &[]);
        assert!(a.windows(2).any(|x| x == ["-F", "/elsewhere/ssh_config"]));
        assert_eq!(&a[a.len() - 2..], ["--", "web"]);
        // A forward request never reads any config file, the imported one included.
        let a = argv_forward(&p, None, 5, &[]);
        assert!(a.windows(2).any(|x| x == ["-F", "/dev/null"]));
        assert!(!a.iter().any(|x| x == "/elsewhere/ssh_config"));
        // An override the person set is passed; the default config is read by ssh without -F.
        p.user = Some("ops".into());
        p.port = Some(2201);
        if let Some(home) = crate::remote::ssh_config::home() {
            p.source = Some(
                crate::remote::ssh_config::default_config_in(&home)
                    .display()
                    .to_string(),
            );
            let a = pane_argv(&p);
            assert!(!a.iter().any(|x| x == "-F"));
            assert!(a.windows(2).any(|x| x == ["-p", "2201"]));
            assert_eq!(&a[a.len() - 2..], ["--", "ops@web"]);
        }
    }

    #[test]
    fn identities_only_reaches_the_pane_the_connection_and_ssh_g() {
        let io = |a: &[String]| a.windows(2).any(|x| x == ["-o", "IdentitiesOnly=yes"]);
        let mut p = prof();
        p.identity_file = None;
        assert!(!io(&pane_argv(&p)) && !io(&base_args(&p, None, 5)) && !io(&config_argv(&p)));
        p.identities_only = true;
        assert!(io(&pane_argv(&p)) && io(&base_args(&p, None, 5)));
        let g = config_argv(&p);
        assert_eq!(g[0], "-G");
        assert!(io(&g));
        assert_eq!(&g[g.len() - 2..], ["--", "me@example.com"]);
        // With an identity file the connection already asks for it once, not twice.
        p.identity_file = Some("/k".into());
        let n = base_args(&p, None, 5)
            .iter()
            .filter(|x| *x == "IdentitiesOnly=yes")
            .count();
        assert_eq!(n, 1);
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
