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
    /// `-o HostName=`: where the connection goes instead of `host`.
    pub hostname: Option<String>,
}

/// Options that take no argument.
const FLAGS: &str = "46AaCfgKkMnqsTtvXxYy";
/// Options that take one.
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpRSw";
/// The destination of an `ssh` argument list (program first). `None` for a call that opens no
/// session in this terminal (`-G`, `-N`, `-V`, `-Q`, `-W`, `-O`), for an option this does not
/// know, and for a destination that is not a plain name or address.
pub(super) fn parse(argv: &[String]) -> Option<Destination> {
    let mut words = argv.iter().skip(1).map(String::as_str);
    let (mut target, mut user, mut port, mut hostname) = (None, None, None, None);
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
            if !WITH_VALUE.contains(letter) || matches!(letter, 'O' | 'Q' | 'W') {
                return None;
            }
            let rest = &letters[at + letter.len_utf8()..];
            let value = if rest.is_empty() { words.next()? } else { rest };
            match letter {
                'l' => user = Some(value.to_owned()),
                'p' => port = Some(value.parse().ok()?),
                'o' => {
                    // `Key=value`, `Key value` and `Key = value` are all accepted by ssh.
                    let gap = |c: char| c == '=' || c.is_whitespace();
                    if let Some((key, v)) = value.trim().split_once(gap)
                        && key.eq_ignore_ascii_case("hostname")
                    {
                        // ssh keeps the first value it is given.
                        hostname = hostname.or_else(|| plain(v.trim_matches(gap)));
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
    Some(Destination {
        host: plain(target)?,
        user,
        port,
        hostname,
    })
}

/// A host name or address, without the trailing dot of a fully qualified name.
fn plain(host: &str) -> Option<String> {
    let host = host.strip_suffix('.').unwrap_or(host);
    let ok = !host.is_empty()
        && host.len() <= 255
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || ".-_:%".contains(c));
    ok.then(|| host.to_owned())
}

fn names(p: &crate::remote::profile::Profile, host: &str) -> bool {
    p.ssh_alias.as_deref() == Some(host)
        || p.host.trim_end_matches('.').eq_ignore_ascii_case(host)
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
                names(p, &d.host)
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

    /// The protected label of any saved host on the machine a typed destination names. Another
    /// user or port is still that machine, so neither lifts the protection.
    fn protected_destination(&self, d: &Destination) -> Option<String> {
        let labels = self.labels();
        let found: Vec<String> = self
            .rx()
            .hosts
            .locked()
            .profiles
            .iter()
            .filter(|p| {
                names(p, &d.host) || d.hostname.as_deref().is_some_and(|h| names(p, h))
            })
            .filter_map(|p| {
                crate::remote::environments::for_host(
                    &labels,
                    p.environment.as_deref(),
                    p.group.as_deref(),
                )
            })
            .collect();
        found.into_iter().find(|name| self.label_protected(name))
    }

    /// The identity fields for a typed `ssh`: the destination, the label of the saved host it
    /// matches, and the environment: a protected one of that machine first.
    pub(super) fn typed_destination(&self, d: &Destination) -> Value {
        let matches = self.saved_matches(d);
        // Two saved hosts for one destination: name neither.
        let label = match matches.as_slice() {
            [(label, _)] => Some(label.clone()),
            _ => None,
        };
        let environment = self
            .protected_destination(d)
            .or_else(|| matches.iter().find_map(|(_, env)| env.clone()));
        json!({
            "destination": d.host,
            "saved_label": label,
            "environment": environment.map(|name| self.label_view(&name)),
        })
    }

    /// The protected label an `ssh` in front of `session` was told to reach, read now (CONN-004).
    /// Read from the system with no process started. A pane Seyal opened on a host carries its
    /// own label and is left to it.
    pub(crate) fn typed_ssh_protection(&self, session: &str) -> Option<String> {
        if self
            .st
            .meta
            .locked()
            .get(session)
            .is_some_and(|m| m.host.is_some())
        {
            return None;
        }
        let group = self.get(session).ok()?.pids().1?;
        let pid = u32::try_from(group).ok()?;
        let program = crate::platform::process::foreground_executable(pid, pid)?;
        if program.rsplit('/').next() != Some("ssh") {
            return None;
        }
        let destination = parse(&crate::platform::process::argv(pid)?)?;
        self.protected_destination(&destination)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to(line: &str) -> Option<(String, Option<String>, Option<u16>)> {
        destination(line).map(|d| (d.host, d.user, d.port))
    }

    fn destination(line: &str) -> Option<Destination> {
        parse(&line.split(' ').map(str::to_owned).collect::<Vec<_>>())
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
            "ssh -N -L 8080:localhost:80 mac-mini",
            "ssh -Q cipher",
            "ssh -p many mac-mini",
            "ssh ssh://me:secret@mac-mini",
            "ssh $(whoami)",
            "ssh -p",
        ] {
            assert_eq!(to(line), None, "{line}");
        }
    }

    #[test]
    fn arguments_keep_their_spaces_and_hostname_is_followed() {
        let argv = |a: &[&str]| parse(&a.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>());
        let twice = argv(&["ssh", "-o", "HostName=first", "-oHostName=second", "jump"]).unwrap();
        assert_eq!(twice.hostname.as_deref(), Some("first"));
        for a in [
            &["ssh", "-o", "ServerAliveInterval 30", "prod"][..],
            &["ssh", "-i", "/Users/a/my keys", "prod"],
            &["ssh", "-o", "ProxyCommand=nc %h %p", "prod"],
            &["ssh", "prod."],
        ] {
            assert_eq!(argv(a).unwrap().host, "prod", "{a:?}");
        }
        for a in [
            &["ssh", "-o", "HostName=db.example", "jump"][..],
            &["ssh", "-oHostName db.example.", "jump"],
            &["ssh", "-o", "hostname = db.example", "jump"],
        ] {
            let d = argv(a).unwrap();
            assert_eq!(
                (d.host.as_str(), d.hostname.as_deref()),
                ("jump", Some("db.example")),
                "{a:?}"
            );
        }
    }
}
