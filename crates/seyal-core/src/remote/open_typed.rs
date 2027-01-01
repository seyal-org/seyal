//! `host.read_address` reads a typed address or ssh line back as fields; `remote.open_typed`
//! opens a pane running exactly that ssh, or ssh rebuilt from a remembered typed host. Nothing
//! is added to the words and no host is saved.

use std::sync::{Arc, MutexGuard};

use serde::Deserialize;
use serde_json::{Value, json};

use super::ssh_text::{self, Address, Refusal};
use crate::runtime::{CallResult, PanePlacement, Runtime, err};
use crate::sync::LockExt;

fn refused(r: Refusal) -> crate::proto::ErrorBody {
    err("invalid_params", r.message())
}

impl Runtime {
    /// Runs nothing and reads no file.
    pub(super) fn host_read_address(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Read {
            text: String,
        }
        let a: Read = crate::runtime::params(p)?;
        let read = ssh_text::parse(&a.text).map_err(refused)?;
        let home = super::ssh_config::home();
        let identity_path = read
            .identity_file
            .as_deref()
            .and_then(|f| ssh_text::identity_path(f, home.as_deref()));
        let suggested_name = {
            let hosts = self.rx().hosts.locked();
            ssh_text::suggested_name(&read.host, |n| hosts.profiles.iter().any(|x| x.label == n))
        };
        // A label names a host where a name is typed, never inside a command ssh reads itself.
        let by_label = !read.command;
        let saved_host_id = match self.saved_matches(&destination(&read), by_label).as_slice() {
            [(id, ..)] => Some(id.clone()),
            _ => None,
        };
        let saved_exact = saved_host_id
            .as_deref()
            .map(|id| self.matched_as_written(id, &read.host, by_label));
        Ok(json!({
            "kind": if read.command { "command" } else { "address" },
            "display": read.display(),
            "user": read.user,
            "host": read.host,
            "port": read.port,
            "jump": read.jump,
            "identity_file": read.identity_file,
            "identity_path": identity_path,
            "key_name": read.key_name(),
            "config_file": read.config_file,
            "other": read.other,
            "other_count": read.other_count,
            "remote_command": read.remote_command,
            "suggested_name": suggested_name,
            "saved_host_id": saved_host_id,
            "saved_exact": saved_exact,
        }))
    }

    pub(super) fn remote_open_typed(self: &Arc<Self>, p: Value) -> CallResult {
        // Authority comes before anything typed is looked at.
        if !the_person_asks() {
            return Err(err(
                "denied",
                "remote.open_typed runs an ssh command line you wrote, so only you can run it: use the Seyal window, or seyalctl from a terminal outside Seyal",
            ));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Open {
            text: Option<String>,
            typed_id: Option<String>,
            pane: String,
            placement: String,
            dir: Option<String>,
            /// Go to a pane that runs this already, where there is one.
            #[serde(default)]
            reuse: bool,
        }
        let a: Open = crate::runtime::params(p)?;
        if a.pane.is_empty() {
            return Err(err("invalid_params", "pane is required"));
        }
        // The words for ssh, what to call the pane and what they point at.
        let (words, display, to) = match (&a.text, &a.typed_id) {
            (Some(text), None) => {
                let read = ssh_text::parse(text).map_err(refused)?;
                let (display, to) = (read.display(), destination(&read));
                let home = super::ssh_config::home();
                (expand_config(read.words, home.as_deref()), display, to)
            }
            (None, Some(id)) => {
                let entry = self.typed_entry(id)?;
                if !entry.replayable() {
                    return Err(err(
                        "invalid_params",
                        "That command used ssh options Seyal does not keep, so it cannot be opened in one step. Type the command again.",
                    ));
                }
                let route = entry.route;
                (route.words(), route.display(), route.destination())
            }
            _ => {
                return Err(err(
                    "invalid_params",
                    "give exactly one of text or typed_id",
                ));
            }
        };
        let placement = PanePlacement::parse(a.pane.clone(), &a.placement, a.dir.as_deref())?;
        // Held to the end: of several asking at once, the later ones find what the first opened.
        let _one = a.reuse.then(|| self.st.reuse_gate.locked());
        if a.reuse {
            if self.model.locked().workspace_of_pane(&a.pane).is_none() {
                return Err(err("not_found", format!("no pane {}", a.pane)));
            }
            let existing = self.panes_running(&words);
            if !existing.is_empty() {
                return Ok(json!({"existing": existing}));
            }
        }
        let (_handoff, session) = self.placed_session_ready(&a.pane)?;
        let environment = self.protected_destination(&to);
        // census: remote.open_typed
        let mut argv = vec![super::ssh::program()];
        argv.extend(words.iter().cloned());
        let attempt = self.attempt_placed_session(
            &session,
            &argv,
            placement,
            crate::runtime::state::SessMeta {
                host: Some(display.clone()),
                environment,
                typed_open: true,
                ssh_words: Some(words),
                ..Default::default()
            },
        )?;
        let (result, placement_check) = match attempt {
            crate::runtime::PlacementAttempt::Placed(result, check) => (result, check),
            crate::runtime::PlacementAttempt::Refused(result) => {
                return Ok(json!({"placement": result}));
            }
        };
        if let Some(id) = &a.typed_id {
            self.typed_opened(id);
        }
        let mut reply = json!({"session": session, "pane": result.pane, "tab": result.tab,
            "display": display, "placement": a.placement});
        if let Some(check) = placement_check {
            reply["placement_check"] = json!(check);
        }
        let mut event = reply.clone();
        event["host_id"] = Value::Null;
        self.emit("remote.session_opened", event);
        Ok(reply)
    }

    /// What must hold before a pane is opened on another machine. The returned guard keeps a
    /// live handoff out until the pane is placed.
    pub(super) fn placed_session_ready(
        &self,
        pane: &str,
    ) -> Result<(MutexGuard<'_, ()>, String), crate::proto::ErrorBody> {
        if self.model.locked().workspace_of_pane(pane).is_none() {
            return Err(err("not_found", format!("no pane {pane}")));
        }
        let handoff = self.origin_handoff.try_lock().map_err(|_| {
            err(
                "busy",
                "saved-host pane startup overlaps live handoff; retry when handoff finishes",
            )
        })?;
        self.refuse_layout_if_handed_off()?;
        if self.occupied_session_count() >= self.max_sessions() {
            return Err(err("busy", "too many sessions"));
        }
        self.grant_kind_admit("session")?;
        Ok((handoff, self.reserve_session_id()?))
    }
}

/// Whether the person at this computer is asking: not a token, an approved call, another
/// machine's grant or a narrowed caller.
pub(crate) fn the_person_asks() -> bool {
    let c = crate::access::current();
    crate::access::acts_for_person(&c)
        && c.token.is_none()
        && c.approved_for.is_none()
        && c.remote_grant.is_none()
}

/// ssh expands a leading `~/` itself in `-i` and `-S` but not in `-F` or `-E`, where the person's
/// shell would have done it: without this a pasted `ssh -F ~/work.conf host` fails. No other word changes. It
/// reads as far as ssh reads options: nothing of a remote command is touched.
fn expand_config(mut words: Vec<String>, home: Option<&std::path::Path>) -> Vec<String> {
    let (mut at, mut destination) = (0, false);
    while let Some(word) = words.get(at) {
        if word == "--" {
            break;
        }
        let Some(letters) = word.strip_prefix('-').filter(|l| !l.is_empty()) else {
            if destination {
                break;
            }
            destination = true;
            at += 1;
            continue;
        };
        let follows = ssh_text::value_follows(letters);
        at += 1;
        if matches!(follows, Some('F' | 'E'))
            && let (Some(home), Some(value)) = (home, words.get_mut(at))
            && let Some(rest) = value.strip_prefix("~/")
        {
            *value = home.join(rest).display().to_string();
        }
        at += usize::from(follows.is_some());
    }
    words
}

/// What a typed line points at, for matching saved hosts.
pub(crate) fn destination(read: &Address) -> ssh_text::Destination {
    let trim = |h: &str| h.strip_suffix('.').unwrap_or(h).to_owned();
    ssh_text::Destination {
        host: trim(&read.host),
        user: read.user.clone(),
        port: read.port,
        hostname: read.hostname.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::expand_config;
    use std::path::Path;

    #[test]
    fn only_the_config_files_tilde_is_expanded() {
        let run = |line: &str| {
            let words = line.split(' ').map(str::to_owned).collect();
            expand_config(words, Some(Path::new("/h/me"))).join(" ")
        };
        assert_eq!(run("-F ~/w.conf -i ~/k h"), "-F /h/me/w.conf -i ~/k h");
        assert_eq!(run("-F /etc/x h"), "-F /etc/x h");
        // ssh opens the log file as written, too.
        assert_eq!(
            run("-E ~/ssh.log -S ~/ctl h"),
            "-E /h/me/ssh.log -S ~/ctl h"
        );
        assert_eq!(run("h ls ~/x"), "h ls ~/x");
        assert_eq!(run("h ls -F ~/x"), "h ls -F ~/x");
        assert_eq!(run("-l me h cat -F ~/x"), "-l me h cat -F ~/x");
        // ssh still reads options right after the destination.
        assert_eq!(run("-vF ~/w h"), "-vF /h/me/w h");
        assert_eq!(run("h -F ~/w uptime"), "h -F /h/me/w uptime");
        assert_eq!(run("-- h -F ~/x"), "-- h -F ~/x");
    }
}
