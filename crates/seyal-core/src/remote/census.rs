//! The census of everything Seyal runs over ssh (CONN-001, #446): each action that can touch a
//! remote machine and the exact command or ssh request it makes. Nothing else may reach a remote.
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
        "ssh <base> -O check -- <dest>",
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
        "ssh <base> -o ControlMaster=yes -o ControlPersist=no -N -f -- <dest>, then ssh <base> -O exit -- <dest>",
        "unmanaged profile: a sign-in test on a private, temporary control path",
    ),
    row(
        "host.status",
        NoCommand,
        "ssh <base> -O check -- <dest>",
        "managed profile marked connected",
    ),
    row(
        "host.disconnect",
        NoCommand,
        "ssh -F /dev/null <base> -O cancel -L|-R <spec> -- <dest>",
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
        "ssh -F /dev/null <base> -O forward -L|-R <spec> -- <dest>",
        "",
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
        "ssh -F /dev/null <base> -O cancel -L|-R <spec> -- <dest>",
        "",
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
        "<method> '<params>'",
        "with forward_id: sent as a protocol call over the forwarded seyald socket, not as an ssh command",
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
        "size of the target (unless overwrite) and of the partial `<part>`",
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
        "ssh -tt [-p <port>] [-i <identity>] [-J <jump>] -a|-A [-o ServerAliveInterval=<n>] -- <dest>",
        "",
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
];

/// What the placeholders in `REMOTE_COMMANDS` stand for. Every value is ssh arguments or a shell
/// command except `<dest>`, `<host>` and `<part>`, which are described in words.
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    (
        "<base>",
        "-o BatchMode=yes -o ConnectTimeout=<s> [-o ServerAliveInterval=<n> -o ServerAliveCountMax=3] [-p <port>] [-i <identity> -o IdentitiesOnly=yes] [-J <jump>] -a|-A -x -o ForwardX11=no [-o ClearAllForwardings=yes] [-o ControlPath=<private socket>]",
    ),
    ("<dest>", "`[user@]host` of the saved profile"),
    ("<host>", "the destination given to the action"),
    ("<part>", "the partial upload, `<remote_path>.seyal-part`"),
    (
        "<direct>",
        "ssh -a -x -o ForwardX11=no -o ClearAllForwardings=yes -o BatchMode=yes -o ConnectTimeout=<s> -o ServerAliveInterval=15 -- <host>",
    ),
    ("<sha256>", crate::remote::ssh::SHA_CMD),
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
    out.push("| Placeholder | Stands for |".to_string());
    out.push("|---|---|".to_string());
    for (k, v) in PLACEHOLDERS {
        let words = matches!(*k, "<dest>" | "<host>" | "<part>");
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
        assert_eq!(crate::remote::copy::PART, ".seyal-part");
    }
}
