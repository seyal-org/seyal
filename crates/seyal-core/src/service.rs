//! Service-manager unit generation for `seyald` (SCRIPT-002): a systemd user unit or a launchd
//! agent that runs the daemon, reloads config and stops it through the daemon's own flags. Pure
//! text generation; nothing is installed.

#[path = "service_managed.rs"]
pub(crate) mod managed;
pub use managed::{supervise, wait_for_stop};

pub const KINDS: &[&str] = &["systemd", "launchd"];

fn check(label: &str, v: &str) -> Result<(), String> {
    if v.is_empty() || v.len() > 4096 || v.chars().any(|c| c.is_control() || c == '"') {
        return Err(format!(
            "{label} must be 1-4096 characters without control characters or quotes"
        ));
    }
    if !v.starts_with('/') {
        return Err(format!("{label} must be an absolute path"));
    }
    Ok(())
}

fn systemd_quote(v: &str) -> String {
    format!(
        "\"{}\"",
        v.replace('\\', "\\\\")
            .replace('%', "%%")
            .replace('$', "$$")
    )
}

fn xml(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The unit text for `kind`, running `exe` with the socket at `socket`.
pub fn unit(kind: &str, exe: &str, socket: &str) -> Result<String, String> {
    check("executable", exe)?;
    check("socket", socket)?;
    match kind {
        "systemd" => {
            let (e, s) = (systemd_quote(exe), systemd_quote(socket));
            Ok(format!(
                "[Unit]\nDescription=Seyal headless runtime\n\n[Service]\nType=simple\nExecStart={e} --supervise {s}\n\
ExecReload={e} --reload {s}\nExecStop={e} --stop --wait {s}\nRestart=on-failure\nRestartSec=2\n\
NoNewPrivileges=yes\nPrivateTmp=no\n\n[Install]\nWantedBy=default.target\n"
            ))
        }
        "launchd" => Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
  <key>Label</key><string>{}</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>--supervise</string>\n    <string>{}</string>\n  </array>\n\
  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n</dict>\n</plist>\n",
            seyal_client::channel::DAEMON_LABEL,
            xml(exe),
            xml(socket)
        )),
        other => Err(format!(
            "unknown service manager {other:?}; use systemd or launchd"
        )),
    }
}
