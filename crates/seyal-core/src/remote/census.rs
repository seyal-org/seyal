//! The census of everything Seyal runs over ssh (CONN-001, #446): each action that can touch a
//! saved host or ssh destination and the exact command or ssh request it makes, and the actions
//! that reach one only by calling a listed action (`DELEGATES`). Nothing else may reach a saved
//! host or ssh destination. (Git remotes reached by agent git actions are not ssh hosts of Seyal's
//! and are outside this table.)
//!
//! `docs/runtime.md` and the website security page carry this table word for word, and
//! `tests/remote_census.rs` keeps them equal. That test also scans the source for the tokens that
//! build an ssh run or a remote command (`TOKENS`): every hit must carry a `// census: <action>`
//! marker (on its line or within the few lines above) naming an action listed here, and every
//! action listed here must be named by a marker. Term calls are counted per file in the test.
//! The scan is a guard against an unlisted command being added by accident, not a proof: code
//! that hides the tokens can evade it, so review still checks new remote code against this table.

/// What a row does on the remote machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Runs the shown command in a non-interactive remote shell.
    Command,
    /// Opens an interactive login shell in a pane; the person types everything that runs.
    Session,
    /// Runs nothing remotely: it opens or closes the connection, or asks the local ssh control
    /// connection for a forward or its state.
    NoCommand,
}

impl Reach {
    pub const fn label(self) -> &'static str {
        match self {
            Reach::Command => "runs this command",
            Reach::Session => "interactive login shell",
            Reach::NoCommand => "no command",
        }
    }
}

pub struct RemoteCommand {
    pub action: &'static str,
    pub reach: Reach,
    /// The exact command. `<base>`, `<dest>`, `'<path>'` and the other placeholders are described
    /// in `PLACEHOLDERS`; quoted placeholders are single-quoted for the remote shell.
    pub command: &'static str,
    /// When it runs, if not on every call.
    pub when: &'static str,
}

const fn row(
    action: &'static str,
    reach: Reach,
    command: &'static str,
    when: &'static str,
) -> RemoteCommand {
    RemoteCommand {
        action,
        reach,
        command,
        when,
    }
}

/// The `host.check` probe.
pub const CHECK_PROBE: &str = "uname -sm 2>/dev/null; echo @; command -v seyalctl 2>/dev/null; echo @; command -v seyald 2>/dev/null";
/// The `host.check` protocol question, asked only when the probe found both programs.
pub const CHECK_INFO: &str = "seyalctl core.info '{}'";

use Reach::{Command, NoCommand, Session};

pub const REMOTE_COMMANDS: &[RemoteCommand] = &[
    row(
        "host.connect",
        NoCommand,
        "ssh -F /dev/null <base> -O check -- <dest>",
        "managed profile: is the connection already up",
    ),
    row(
        "host.connect",
        NoCommand,
        "ssh <base> -o ControlMaster=yes -o ControlPersist=900 -N -f -- <dest>",
        "managed profile",
    ),
    row(
        "host.connect",
        NoCommand,
        "ssh <user-base> -O check -- <dest>",
        "unmanaged profile: is your own ssh connection sharing (ControlMaster) already up for it",
    ),
    row(
        "host.connect",
        NoCommand,
        "ssh <base> -o ControlMaster=yes -o ControlPersist=5 -N -f -- <dest>, then ssh <base> -O exit -- <dest>",
        "unmanaged profile otherwise: a sign-in test on a private, temporary control path",
    ),
    row(
        "host.connect",
        NoCommand,
        "ssh -F /dev/null <base> -O forward -L|-R|-D <spec> -- <dest>",
        "managed profile: each saved forward rule marked auto_start that is not open yet; the ssh control connection only",
    ),
    row(
        "host.status",
        NoCommand,
        "ssh -F /dev/null <base> -O check -- <dest>",
        "managed profile marked connected",
    ),
    row(
        "host.disconnect",
        NoCommand,
        "ssh -F /dev/null <base> -O cancel -L|-R|-D <spec> -- <dest>",
        "each open forward; also host.remove, a connection change by host.edit and revoking the grant that owns the connection",
    ),
    row(
        "host.disconnect",
        NoCommand,
        "ssh <base> -O exit -- <dest>",
        "managed profile; also host.remove, a connection change by host.edit, revoking the owning grant and Seyal shutting down",
    ),
    row(
        "forward.open",
        NoCommand,
        "ssh -F /dev/null <base> -O forward -L|-R|-D <spec> -- <dest>",
        "also for a saved rule (rule_id); the ssh control connection only",
    ),
    row(
        "forward.socket",
        NoCommand,
        "ssh -F /dev/null <base> -O forward -L <local socket>:<remote socket> -- <dest>",
        "",
    ),
    row(
        "forward.close",
        NoCommand,
        "ssh -F /dev/null <base> -O cancel -L|-R|-D <spec> -- <dest>",
        "also when the grant that opened the forward ends, and at start for forwards a run that crashed left open (through that run's control socket), and after a forward request that timed out",
    ),
    row(
        "host.check",
        NoCommand,
        "ssh -F /dev/null <base> -O check -- <dest> (unmanaged: <user-base>)",
        "first: is a shared connection already open, so that the run would check nothing anew",
    ),
    row(
        "host.check",
        NoCommand,
        "ssh -G [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -- <dest>",
        "then: your local StrictHostKeyChecking for the host; connects to nothing",
    ),
    row("host.check", Command, CHECK_PROBE, ""),
    row(
        "host.check",
        Command,
        CHECK_INFO,
        "only when the probe found seyalctl and seyald",
    ),
    row(
        "host.exec",
        Command,
        "<command>",
        "exactly the command given",
    ),
    row(
        "host.api",
        Command,
        "seyalctl [--limits '<limits>'] '<method>' '<params>'",
        "without forward_id; --limits only for a limited caller",
    ),
    row(
        "host.api",
        Command,
        "core.restrict '<limits>', then <method> '<params>'",
        "with forward_id: protocol calls over the forwarded seyald socket, not ssh commands; core.restrict is always sent first",
    ),
    row(
        "token.revoke",
        Command,
        "[env SEYAL_SOCKET='<socket>'] seyalctl token.revoke '<params>'",
        "when a token that holds a grant on this host is revoked or ends; tells that host to stop the work the token started",
    ),
    row(
        "host.ports",
        Command,
        crate::remote::ports::DISCOVER_CMD,
        "",
    ),
    row(
        "host.copy_to",
        Command,
        "if [ -f '<path>' ]; then wc -c < '<path>'; else echo -; fi",
        "size of the partial `<part>`",
    ),
    row(
        "host.copy_to",
        Command,
        "if [ -d '<path>' ]; then echo dir; elif [ -e '<path>' ] || [ -L '<path>' ]; then echo other; else echo none; fi",
        "what is at the target: a folder is refused, and so is anything else unless overwrite; checked again before the rename",
    ),
    row(
        "host.copy_to",
        Command,
        "head -c <n> '<path>' | <sha256> and cat '<path>' | <sha256>",
        "to resume, and to verify the finished partial",
    ),
    row(
        "host.copy_to",
        Command,
        ": > '<part>'",
        "starting from zero",
    ),
    row(
        "host.copy_to",
        Command,
        "cat >> '<part>'",
        "each chunk, sent on stdin",
    ),
    row(
        "host.copy_to",
        Command,
        "rm -f '<part>'",
        "the checksum did not match",
    ),
    row(
        "host.copy_to",
        Command,
        "mv -f '<part>' '<remote_path>'",
        "verified",
    ),
    row(
        "host.copy_from",
        Command,
        "if [ -f '<path>' ]; then wc -c < '<path>'; else echo -; fi",
        "",
    ),
    row(
        "host.copy_from",
        Command,
        "head -c <n> '<path>' | <sha256> and cat '<path>' | <sha256>",
        "to resume, and to verify",
    ),
    row(
        "host.copy_from",
        Command,
        "tail -c +<offset> '<remote_path>' | head -c <n>",
        "each chunk",
    ),
    row(
        "remote.open_session",
        Session,
        "ssh -tt [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a|-A [-o ServerAliveInterval=<n>] -- <dest>",
        "",
    ),
    row(
        "closed.reopen",
        Session,
        "ssh -tt [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a|-A [-o ServerAliveInterval=<n>] -- <dest>",
        "Reconnect an ended pane to its saved host, after a person confirms. **Not in release 1.0.0.**",
    ),
    row(
        "remote.open_typed",
        Session,
        "ssh <your words>",
        "the ssh command line the person typed or pasted, run in a pane; nothing is added, and only a leading `~/` of a `-F` or `-E` file is written out in full. With typed_id: `ssh [-p <port>] [-l <user>] [-i <identity>] [-F <file>] [-J <jump>] [-o HostName=<name>] -- <host>`, from the fields kept of a remembered typed host",
    ),
    row(
        "remote.reopen_session",
        Session,
        "ssh -tt [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a|-A [-o ServerAliveInterval=<n>] -- <dest>",
        "Reconnect: the saved host of the pane, again in that pane",
    ),
    row(
        "host.install_key",
        Session,
        "ssh-copy-id -i <key.pub> [-F <file>] [-p <port>] [-o IdentityFile=<identity>] [-o IdentitiesOnly=yes] [-o ProxyJump=<jump>] <dest>",
        "only with confirm:true, after the preview showed this command; in a pane, so the password prompt reaches you; adds the key to ~/.ssh/authorized_keys unless it is already there",
    ),
    row(
        "host.install_key",
        Command,
        "sh -c '<install script>' seyal '<public key line>'",
        "only with confirm:true and when ssh-copy-id is not found; run through ssh -tt (as remote.open_session) in a pane; the script creates ~/.ssh (mode 700), appends the key line unless it is already there and sets ~/.ssh/authorized_keys to mode 600",
    ),
    row(
        "sshkey.list",
        NoCommand,
        "ssh -G [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -- <dest>",
        "once per saved host: prints what your local ssh config gives the host; connects to nothing (any `Match exec` command in your config still runs, as for every ssh run)",
    ),
    row(
        "host.known_hosts_path",
        NoCommand,
        "ssh -G [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -- <dest>",
        "one local evaluation of your ssh config, to say which known_hosts file the host uses; connects to nothing (`Match exec` commands in your config still run)",
    ),
    row(
        "remote.session",
        Session,
        "ssh -tt -a -x -o ForwardX11=no -o ClearAllForwardings=yes -o ServerAliveInterval=15 -- <host>",
        "",
    ),
    row(
        "remote.exec",
        Command,
        "<command>",
        "exactly the command given, over `<direct>`",
    ),
    row(
        "remote.read_file",
        Command,
        "head -c 8388609 -- '<path>'",
        "over `<direct>`",
    ),
    row(
        "remote.write_file",
        Command,
        "t=$(mktemp '<path>'.XXXXXX) && cat > \"$t\" && mv -f \"$t\" '<path>'",
        "over `<direct>`; the text is sent on stdin",
    ),
    row(
        "host.import_ssh_config",
        NoCommand,
        "ssh -G [-F <file>] -- <alias>",
        "one local evaluation of your ssh config per listed alias, plus one `ssh -G -F /dev/null -- seyal-import-defaults` for ssh's built-in defaults; no connection (ssh runs your own `Match exec` commands and name lookups)",
    ),
    row(
        "host.export_ssh_config",
        NoCommand,
        "ssh -G [-F <file>] -- <alias>",
        "only for hosts imported from an ssh config, plus one `ssh -G -F /dev/null -- seyal-import-defaults`; a local evaluation, no connection",
    ),
];

/// What the placeholders in `REMOTE_COMMANDS` stand for. Every value is ssh arguments or a shell
/// command except `<dest>`, `<alias>`, `<file>`, `<host>` and `<part>`, which are described in words.
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    (
        "<base>",
        "[-F <file>] -o BatchMode=yes -o ConnectTimeout=<s> [-o ServerAliveInterval=<n> -o ServerAliveCountMax=3] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a|-A -x -o ForwardX11=no [-o ClearAllForwardings=yes] [-o ControlPath=<private socket>]",
    ),
    (
        "<user-base>",
        "`<base>` without `-o ControlPath`: your ssh config's own ControlPath applies",
    ),
    (
        "<dest>",
        "`[user@]host` of the saved profile, or `<alias>` for a host imported from an ssh config",
    ),
    ("<alias>", "a `Host` name from your ssh config"),
    (
        "<your words>",
        "the words you typed or pasted after `ssh`, in order, with a leading `~/` of a `-F` or `-E` file written out in full",
    ),
    (
        "<file>",
        "the ssh config an imported host came from, when it is not your default one (the forward and control-check rows use `-F /dev/null` instead)",
    ),
    ("<host>", "the destination given to the action"),
    (
        "<part>",
        "the channel-specific partial upload beside the remote path",
    ),
    (
        "<direct>",
        "ssh -a -x -o ForwardX11=no -o ClearAllForwardings=yes -o BatchMode=yes -o ConnectTimeout=<s> -o ServerAliveInterval=15 -- <host>",
    ),
    ("<sha256>", crate::remote::ssh::SHA_CMD),
];

/// An action that reaches a saved host only by calling a listed action, which then runs the
/// listed command. Its own code builds no ssh run.
pub struct Delegate {
    pub action: &'static str,
    pub via: &'static str,
    pub when: &'static str,
}

const fn via(action: &'static str, via: &'static str, when: &'static str) -> Delegate {
    Delegate { action, via, when }
}

pub const DELEGATES: &[Delegate] = &[
    via(
        "closed.reopen_last",
        "closed.reopen",
        "same confirmation for the newest item. **Not in release 1.0.0.**",
    ),
    via(
        "edit.undo",
        "closed.reopen",
        "when undoing a close that needs to reconnect. **Not in release 1.0.0.**",
    ),
    via(
        "remote.open_url",
        "forward.open",
        "a URL on a saved host: opens a loopback forward",
    ),
    via(
        "forward.rule_remove",
        "forward.close",
        "the removed rule's forward, when it is open",
    ),
    via(
        "remote.fetch_open",
        "host.copy_from",
        "downloads the file, then opens it here",
    ),
    via(
        "compose.call",
        "host.api",
        "an item that lives on another host",
    ),
    via("files.list", "host.api", "with host_id"),
    via("files.preview", "host.api", "with host_id"),
    via("files.select", "host.api", "with host_id"),
    via("inbox.list", "host.api", "with hosts"),
    via("inbox.dismiss", "host.api", "with host_id"),
    via("inbox.snooze", "host.api", "with host_id"),
    via("inbox.restore", "host.api", "with host_id"),
    via("agent.list", "host.api", "with host_id"),
    via("agent.get", "host.api", "with host_id"),
    via(
        "(a grant ends)",
        "forward.close, host.disconnect",
        "a revoked or expired grant's forwards and connections are closed; no remote command",
    ),
];

/// Text of one markdown table cell: pipes escaped, wrapped in a code span when asked.
fn cell(s: &str, code: bool) -> String {
    let s = s.replace('|', "\\|");
    if code && !s.is_empty() {
        format!("`{s}`")
    } else {
        s
    }
}

/// The table as markdown rows (header included), as the docs carry it.
pub fn markdown() -> Vec<String> {
    let mut out = vec![
        "| Action | On the remote | Command | When |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    for r in REMOTE_COMMANDS {
        out.push(format!(
            "| `{}` | {} | {} | {} |",
            r.action,
            r.reach.label(),
            cell(r.command, true),
            cell(r.when, false)
        ));
    }
    out.push(String::new());
    out.push("| Action | Reaches the host through | When |".to_string());
    out.push("|---|---|---|".to_string());
    for d in DELEGATES {
        let action = if d.action.starts_with('(') {
            d.action.to_string()
        } else {
            format!("`{}`", d.action)
        };
        let vias: Vec<String> = d.via.split(", ").map(|v| format!("`{v}`")).collect();
        out.push(format!(
            "| {action} | {} | {} |",
            vias.join(", "),
            cell(d.when, false)
        ));
    }
    out.push(String::new());
    out.push("| Placeholder | Stands for |".to_string());
    out.push("|---|---|".to_string());
    for (k, v) in PLACEHOLDERS {
        let words = matches!(
            *k,
            "<dest>" | "<host>" | "<part>" | "<user-base>" | "<alias>" | "<file>" | "<your words>"
        );
        out.push(format!("| `{k}` | {} |", cell(v, !words)));
    }
    out
}

/// Every action named in the table.
pub fn actions() -> Vec<&'static str> {
    let mut v: Vec<&str> = REMOTE_COMMANDS.iter().map(|r| r.action).collect();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_grouped_and_cells_escape_pipes() {
        let mut seen: Vec<&str> = Vec::new();
        for r in REMOTE_COMMANDS {
            if seen.last() != Some(&r.action) {
                assert!(!seen.contains(&r.action), "{} rows are split", r.action);
                seen.push(r.action);
            }
        }
        let md = markdown().join("\n");
        assert!(md.contains("-L\\|-R"));
        assert!(!md.contains("-L|-R"));
        assert_eq!(
            REMOTE_COMMANDS
                .iter()
                .find(|r| r.action == "remote.read_file")
                .unwrap()
                .command,
            format!("head -c {} -- '<path>'", crate::remote::MAX_READ + 1)
        );
        assert_eq!(
            crate::remote::copy::PART,
            seyal_client::channel::TRANSFER_PART_SUFFIX
        );
        let listed = actions();
        for d in DELEGATES {
            for v in d.via.split(", ") {
                assert!(
                    listed.contains(&v),
                    "{} goes through unlisted {v}",
                    d.action
                );
            }
        }
    }
}
