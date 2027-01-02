//! Install a public key on a saved host (CONN-011, #456): `host.install_key`.
//!
//! This changes `~/.ssh/authorized_keys` on the remote, so it is explicit and previewed. Without
//! `confirm: true` the action only reads the local `.pub` file and runs the local `ssh-keygen -l`
//! on it, then returns the exact command, the host and the key's fingerprint; no connection is
//! made. With `confirm: true` it opens a pane running that command, so the host's own
//! authentication (a password prompt, a key passphrase, a host-key question) reaches the person
//! typing in the pane. Seyal reads no secret and keeps nothing: the only file read is the public
//! key.
//!
//! The command is the user's own `ssh-copy-id` (setting `remote.ssh_copy_id_path`), or, when that
//! program is not found, one POSIX `sh` command run through the user's `ssh`. Both add the key
//! only when its line is not already present.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::remote::profile::Profile;
use crate::remote::sshkeys::{KeyLine, expand, run};
use crate::remote::{quote, ssh};
use crate::runtime::{CallResult, Runtime, err};

/// The largest public key file read.
pub(super) const MAX_KEY_FILE: u64 = 16 * 1024;
/// The longest key line accepted.
const MAX_KEY_LINE: usize = 8 * 1024;

/// The `sh` program the fallback runs on the remote. `$1` is the key line. No single quote
/// appears in it, so the whole script is one quoted argument of `sh -c`, whatever the remote
/// login shell is.
pub const REMOTE_SCRIPT: &str = "umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys || exit 1; if grep -qxF -- \"$1\" ~/.ssh/authorized_keys; then echo \"Seyal: the key is already in authorized_keys\"; else [ -z \"$(tail -c 1 ~/.ssh/authorized_keys)\" ] || echo >> ~/.ssh/authorized_keys; printf \"%s\\n\" \"$1\" >> ~/.ssh/authorized_keys && echo \"Seyal: key installed\"; fi";

/// The one line of a public key file, or why it cannot be used.
pub(super) fn key_line(text: &str) -> Result<String, &'static str> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines.next().ok_or("the file is empty")?;
    if lines.next().is_some() {
        return Err("the file holds more than one line; name a file with one public key");
    }
    if line.len() > MAX_KEY_LINE || line.chars().any(char::is_control) {
        return Err("the key line is too long or has control characters");
    }
    let mut parts = line.split(' ').filter(|p| !p.is_empty());
    let kind = parts.next().unwrap_or("");
    let blob = parts.next().unwrap_or("");
    let known = ["ssh-", "ecdsa-", "sk-"]
        .iter()
        .any(|p| kind.starts_with(p));
    let kind_ok = kind
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '@' | '.' | '_'));
    let blob_ok = !blob.is_empty()
        && blob
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    if !(known && kind_ok && blob_ok) {
        return Err("not a public key line (expected `<type> <base64> [comment]`)");
    }
    Ok(line.to_string())
}

/// Shell-quoted words of an argv, as a person would type it.
fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            let plain = !a.is_empty()
                && a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
            if plain { a.clone() } else { quote(a) }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The `ssh-copy-id` argv for a profile. The key to install is `-i`; the profile's own route and
/// identity options go through `-o`, so the user's ssh config keeps applying.
pub fn copy_id_argv(tool: &str, file: &str, p: &Profile) -> Vec<String> {
    let mut argv = vec![tool.to_string(), "-i".into(), file.to_string()];
    // A host imported from a config file other than the default one needs that file again.
    argv.extend(ssh::config_args(p));
    if let Some(port) = p.port {
        argv.extend(["-p".into(), port.to_string()]);
    }
    if let Some(identity) = &p.identity_file {
        argv.extend(["-o".into(), format!("IdentityFile={identity}")]);
    }
    if p.identities_only {
        argv.extend(["-o".into(), "IdentitiesOnly=yes".into()]);
    }
    if let Some(jump) = &p.proxy_jump {
        argv.extend(["-o".into(), format!("ProxyJump={jump}")]);
    }
    argv.push(ssh::destination(p));
    argv
}

/// The remote command of the `sh` fallback for one key line.
pub fn remote_command(key: &str) -> String {
    format!("sh -c {} seyal {}", quote(REMOTE_SCRIPT), quote(key))
}

/// The fallback argv: the saved host's own interactive `ssh` argv with the install command.
pub fn fallback_argv(p: &Profile, key: &str) -> Vec<String> {
    // census: host.install_key
    let mut argv = ssh::pane_argv(p);
    argv.push(remote_command(key));
    argv
}

impl Runtime {
    pub(crate) fn host_install_key(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Install {
            host_id: String,
            public_key_file: String,
            confirm: Option<bool>,
            fingerprint: Option<String>,
            pane: Option<String>,
            placement: Option<String>,
            dir: Option<String>,
        }
        let a: Install = crate::runtime::params(p)?;
        let prof = self.host(&a.host_id)?;
        prof.validate().map_err(|e| err("invalid_params", e))?;
        let destination = ssh::destination(&prof);
        if destination.starts_with('-') {
            return Err(err(
                "invalid_params",
                "the host is not a valid ssh destination",
            ));
        }

        // The public key: a local file of one line, never a private key.
        let f = &a.public_key_file;
        let path = expand(f);
        if !path.is_absolute() || f.len() > 1024 || f.chars().any(char::is_control) {
            return Err(err(
                "invalid_params",
                "public_key_file must be an absolute path or start with ~/",
            ));
        }
        if !f.ends_with(".pub") {
            return Err(err(
                "invalid_params",
                "public_key_file must be the public key (ending in .pub), never the private key",
            ));
        }
        let key = read_public_key(&path)?;
        let file = path.to_string_lossy().to_string();

        let keygen = self.tool("remote.ssh_keygen_path", "ssh-keygen");
        let line = run(&keygen, &["-l", "-f", &file], &[])
            .filter(|o| o.status == Some(0))
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .and_then(KeyLine::parse)
            })
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "ssh-keygen could not read the file as a public key",
                )
            })?;

        let copy_id = self.tool("remote.ssh_copy_id_path", "ssh-copy-id");
        let found = crate::platform::on_path(&copy_id);
        let (method, argv, runs_remotely) = if found {
            (
                "ssh-copy-id",
                copy_id_argv(&copy_id, &file, &prof),
                "ssh-copy-id adds the key to ~/.ssh/authorized_keys on the host unless it is already there"
                    .to_string(),
            )
        } else {
            (
                "sh",
                fallback_argv(&prof, &key),
                "on the host: create ~/.ssh (mode 700), add the key line to ~/.ssh/authorized_keys unless it is already there, set the file to mode 600"
                    .to_string(),
            )
        };
        let command = shell_join(&argv);
        let view = json!({
            "host_id": prof.id, "host_label": prof.label, "destination": destination,
            "method": method, "command": command, "argv": argv,
            "does_on_host": runs_remotely,
            "public_key_file": file, "fingerprint": line.fingerprint, "key_type": line.kind,
            "bits": line.bits, "comment": line.comment,
            "ssh_copy_id": {"path": copy_id, "found": found},
        });
        if a.confirm != Some(true) {
            let mut v = view;
            v["confirm_required"] = json!(true);
            v["note"] = json!(
                "Nothing has run. Repeat with confirm:true, pane and placement to open a pane that runs this command; the password prompt appears there"
            );
            return Ok(v);
        }
        // The fingerprint the preview showed is what is installed: required, so a file changed
        // since the preview is never installed unseen.
        match &a.fingerprint {
            None => {
                return Err(err(
                    "invalid_params",
                    "confirm needs the fingerprint the preview showed",
                ));
            }
            Some(want) if *want != line.fingerprint => {
                return Err(err(
                    "conflict",
                    "the key's fingerprint is not the one that was shown; preview again",
                ));
            }
            Some(_) => {}
        }
        let (Some(pane), Some(placement)) = (a.pane.as_deref(), a.placement.as_deref()) else {
            return Err(err(
                "invalid_params",
                "confirm needs pane and placement ('split' or 'new_tab')",
            ));
        };
        // census: host.install_key
        let (session, attempt) =
            self.spawn_key_tool_pane(&argv, pane, placement, a.dir.as_deref())?;
        let (placed, check) = match attempt {
            crate::runtime::PlacementAttempt::Placed(placed, check) => (placed, check),
            crate::runtime::PlacementAttempt::Refused(result) => {
                return Ok(json!({"placement": result}));
            }
        };
        let mut out = view;
        out["session"] = json!(session);
        out["pane"] = json!(placed.pane);
        out["tab"] = json!(placed.tab);
        if let Some(check) = check {
            out["placement"] = json!(check);
        }
        self.emit("host.install_key_opened", out.clone());
        Ok(out)
    }
}

/// The key line of a public key file: a regular file, small, one key.
pub(super) fn read_public_key(path: &PathBuf) -> Result<String, crate::proto::ErrorBody> {
    use std::io::Read;
    let file = std::fs::File::open(path)
        .map_err(|e| err("not_found", format!("cannot open the public key file: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| err("io", format!("cannot read the public key file: {e}")))?;
    if !meta.is_file() || meta.len() > MAX_KEY_FILE {
        return Err(err(
            "invalid_params",
            "public_key_file must be a regular file of a public key (at most 16 KiB)",
        ));
    }
    let mut text = String::new();
    file.take(MAX_KEY_FILE)
        .read_to_string(&mut text)
        .map_err(|_| err("invalid_params", "the public key file is not text"))?;
    key_line(&text).map_err(|e| err("invalid_params", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_lines_are_one_plain_public_key() {
        assert_eq!(
            key_line("ssh-ed25519 AAAAC3Nza me@laptop\n").unwrap(),
            "ssh-ed25519 AAAAC3Nza me@laptop"
        );
        assert!(key_line("").is_err());
        assert!(key_line("ssh-ed25519 AAAA a\nssh-ed25519 BBBB b\n").is_err());
        assert!(key_line("command=\"id\" ssh-ed25519 AAAA a").is_err());
        assert!(key_line("-----BEGIN OPENSSH PRIVATE KEY-----").is_err());
        assert!(key_line("ssh-ed25519 AA'AA a").is_err());
        assert!(key_line("ssh-ed25519 AAAA a\u{7}b").is_err());
    }

    #[test]
    fn the_remote_script_has_no_single_quote_and_the_command_is_one_quoted_line() {
        assert!(!REMOTE_SCRIPT.contains('\''));
        let c = remote_command("ssh-ed25519 AAAA it's");
        assert!(c.starts_with("sh -c '"));
        assert!(c.ends_with(" seyal 'ssh-ed25519 AAAA it'\\''s'"));
    }

    #[test]
    fn an_imported_host_passes_its_config_file_to_the_tool() {
        let p = Profile {
            id: "h2".into(),
            label: "imported".into(),
            host: "example.test".into(),
            ssh_alias: Some("web".into()),
            source: Some("/work/ssh_config".into()),
            ..Profile::default()
        };
        let v = copy_id_argv("ssh-copy-id", "/k/id.pub", &p);
        assert!(v.windows(2).any(|w| w == ["-F", "/work/ssh_config"]));
        assert_eq!(v.last().unwrap(), "web");
    }

    #[test]
    fn argv_carries_the_profile_route_and_ends_with_the_destination() {
        let p = Profile {
            id: "h1".into(),
            label: "box".into(),
            host: "example.test".into(),
            user: Some("me".into()),
            port: Some(2222),
            proxy_jump: Some("jump".into()),
            identities_only: true,
            ..Profile::default()
        };
        let v = copy_id_argv("ssh-copy-id", "/k/id.pub", &p);
        assert_eq!(&v[..3], ["ssh-copy-id", "-i", "/k/id.pub"]);
        assert!(v.windows(2).any(|w| w == ["-p", "2222"]));
        assert!(v.windows(2).any(|w| w == ["-o", "ProxyJump=jump"]));
        assert_eq!(v.last().unwrap(), "me@example.test");
        let f = fallback_argv(&p, "ssh-ed25519 AAAA a");
        assert!(f.contains(&"--".to_string()));
        assert!(f.last().unwrap().starts_with("sh -c "));
        assert_eq!(f[f.len() - 2], "me@example.test");
    }
}
