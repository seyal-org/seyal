//! Where a typed `ssh` in a local pane points, read from the command line of the program in front.
//! A command line is not proof of a connection, so it grants nothing and offers no remote action.
//! It only ever adds caution: while `ssh` to a saved host with a protected label is in front, the
//! pane is protected. Whatever cannot be read unambiguously gives no destination.

use serde_json::{Value, json};

use crate::sync::LockExt;

/// What the person asked `ssh` to reach.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Destination {
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
}

/// Options that take no argument.
const FLAGS: &str = "46AaCfgKkMNnqsTtvXxYy";
/// Options that take one.
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpRSw";
/// `-o` keys whose value is a command line: its words cannot be told apart from ssh's own once
/// the process table has joined them.
const COMMAND_OPTIONS: [&str; 4] = [
    "proxycommand",
    "localcommand",
    "remotecommand",
    "knownhostscommand",
];

/// The destination of an `ssh` command line (program first). `None` for a call that opens no
/// session of its own (`-G`, `-V`, `-Q`, `-W`, `-O`), for an option this does not know, and for a
/// destination that is not a plain name or address.
pub(super) fn parse(line: &str) -> Option<Destination> {
    let mut words = line.split_whitespace().skip(1);
    let (mut target, mut user, mut port) = (None, None, None);
    let mut options = true;
    while let Some(word) = words.next() {
        if options && word == "--" {
            options = false;
            continue;
        }
        let Some(letters) = word.strip_prefix('-').filter(|l| options && !l.is_empty()) else {
            if target.is_some() {
                break; // The remote command starts here; its words are not ssh's.
            }
            target = Some(word);
            continue;
        };
        for (at, letter) in letters.char_indices() {
            if FLAGS.contains(letter) {
                continue;
            }
            if !WITH_VALUE.contains(letter) || letter == 'O' {
                return None;
            }
            let rest = &letters[at + letter.len_utf8()..];
            let value = if rest.is_empty() { words.next()? } else { rest };
            match letter {
                'l' => user = Some(value.to_owned()),
                'p' => port = Some(value.parse().ok()?),
                'o' => {
                    let key = value.split('=').next().unwrap_or("").to_ascii_lowercase();
                    if COMMAND_OPTIONS.contains(&key.as_str()) {
                        return None;
                    }
                }
                _ => {}
            }
            break;
        }
    }
    let mut target = target?;
    let uri = target.strip_prefix("ssh://");
    if let Some(rest) = uri {
        target = rest.strip_suffix('/').unwrap_or(rest);
    }
    if let Some((name, host)) = target.rsplit_once('@') {
        // A `:` would be a password in a URI: never repeat it.
        if name.contains(':') {
            return None;
        }
        user = Some(name.to_owned());
        target = host;
    }
    if uri.is_some() {
        if let Some(inner) = target.strip_prefix('[') {
            let (host, after) = inner.split_once(']')?;
            if let Some(p) = after.strip_prefix(':') {
                port = Some(p.parse().ok()?);
            }
            target = host;
        } else if let Some((host, p)) = target.split_once(':') {
            port = Some(p.parse().ok()?);
            target = host;
        }
    }
    let plain = !target.is_empty()
        && target.len() <= 255
        && target
            .chars()
            .all(|c| c.is_alphanumeric() || ".-_:%".contains(c));
    plain.then(|| Destination {
        host: target.to_owned(),
        user,
        port,
    })
}

impl crate::runtime::Runtime {
    /// The saved hosts a typed destination means, each with its label and environment. A host
    /// matches by its ssh alias or host name, and not when the typed user or port says something
    /// else than the saved one.
    fn saved_matches(&self, d: &Destination) -> Vec<(String, Option<String>)> {
        let labels = self.labels();
        self.rx()
            .hosts
            .locked()
            .profiles
            .iter()
            .filter(|p| {
                (p.ssh_alias.as_deref() == Some(d.host.as_str())
                    || p.host.eq_ignore_ascii_case(&d.host))
                    && (d.user.is_none() || p.user.is_none() || d.user == p.user)
                    && d.port.is_none_or(|port| port == p.port.unwrap_or(22))
            })
            .map(|p| {
                let env = crate::remote::environments::for_host(
                    &labels,
                    p.environment.as_deref(),
                    p.group.as_deref(),
                );
                (p.label.clone(), env)
            })
            .collect()
    }

    /// The environment of the matched hosts, a protected one first.
    fn matched_environment(&self, matches: &[(String, Option<String>)]) -> Option<String> {
        let names = || matches.iter().filter_map(|(_, env)| env.as_deref());
        names()
            .find(|name| self.label_protected(name))
            .or_else(|| names().next())
            .map(str::to_owned)
    }

    /// The identity fields for a typed `ssh`: the destination, and the label and environment of the
    /// saved host it matches.
    pub(super) fn typed_destination(&self, d: &Destination) -> Value {
        let matches = self.saved_matches(d);
        // Two saved hosts for one destination: name neither, but never hide a protected label.
        let label = match matches.as_slice() {
            [(label, _)] => Some(label.clone()),
            _ => None,
        };
        json!({
            "destination": d.host,
            "saved_label": label,
            "environment": self.matched_environment(&matches).map(|name| self.label_view(&name)),
        })
    }

    /// The protected label an `ssh` in front of `session` was told to reach, read now (CONN-004).
    /// The process table is asked only when the program in front is `ssh`.
    pub(crate) fn typed_ssh_protection(&self, session: &str) -> Option<String> {
        let group = self.get(session).ok()?.pids().1?;
        let pid = u32::try_from(group).ok()?;
        let program = crate::platform::process::foreground_executable(pid, pid)?;
        if program.rsplit('/').next() != Some("ssh") {
            return None;
        }
        let line = crate::keyactions::command_line(group)?;
        let destination = parse(&crate::activity::redact(&line))?;
        self.matched_environment(&self.saved_matches(&destination))
            .filter(|name| self.label_protected(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to(line: &str) -> Option<(String, Option<String>, Option<u16>)> {
        parse(line).map(|d| (d.host, d.user, d.port))
    }

    fn host(h: &str) -> Option<(String, Option<String>, Option<u16>)> {
        Some((h.to_owned(), None, None))
    }

    #[test]
    fn the_destination_is_found_among_options_and_a_remote_command() {
        assert_eq!(to("ssh mac-mini"), host("mac-mini"));
        assert_eq!(to("/usr/bin/ssh -tt -A mac-mini"), host("mac-mini"));
        assert_eq!(
            to("ssh -i ~/.ssh/key -J bastion mac-mini"),
            host("mac-mini")
        );
        assert_eq!(to("ssh mac-mini uptime -p"), host("mac-mini"));
        assert_eq!(to("ssh -- mac-mini"), host("mac-mini"));
        assert_eq!(
            to("ssh -vp2222 me@10.0.0.4"),
            Some(("10.0.0.4".into(), Some("me".into()), Some(2222)))
        );
        assert_eq!(
            to("ssh mac-mini -l me -p 2200"),
            Some(("mac-mini".into(), Some("me".into()), Some(2200)))
        );
        assert_eq!(
            to("ssh ssh://me@[fe80::1]:2022/"),
            Some(("fe80::1".into(), Some("me".into()), Some(2022)))
        );
    }

    #[test]
    fn anything_unclear_names_no_destination() {
        for line in [
            "ssh",
            "ssh -V",
            "ssh -G mac-mini",
            "ssh -W host:22 jump",
            "ssh -O exit mac-mini",
            "ssh -o ProxyCommand=ssh -W %h:%p jump mac-mini",
            "ssh -i /home/a b/key mac-mini",
            "ssh -p many mac-mini",
            "ssh ssh://me:secret@mac-mini",
            "ssh $(whoami)",
            "ssh -p",
        ] {
            assert_eq!(to(line), None, "{line}");
        }
    }
}
