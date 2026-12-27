//! Where a typed `ssh` in a local pane points, read from the command line of the program in front.
//! A command line is not proof of a connection, so it grants nothing and offers no remote action.
//! It only ever adds caution: while `ssh` to a saved host with a protected label is in front, the
//! pane is protected. Whatever cannot be read unambiguously gives no destination.

use serde_json::{Value, json};

use crate::remote::profile::{Profile, valid_user};
use crate::remote::ssh_text::{
    Destination, keyword, login, scan, split_target, written_name as plain,
};
use crate::sync::LockExt;

/// The destination of an `ssh` argument list (program first). `None` for a call that opens no
/// session in this terminal (`-G`, `-N`, `-V`, `-Q`, `-W`, `-O`), for an option this does not
/// know, and for a destination that is not a plain name or address. The user and port are the
/// ones `login` reads; one that cannot be read is left out, never replaced by a later one.
pub(crate) fn parse(argv: &[String]) -> Option<Destination> {
    let read = scan(argv.iter().skip(1).map(String::as_str)).ok()?;
    let target = split_target(read.target?)?;
    // A `:` would be a password in a URI: never repeat it.
    if target.user.is_some_and(|name| name.contains(':')) {
        return None;
    }
    // A `-p` or URI port that is no number: nothing is said at all.
    let numbers = read.options.iter().filter(|o| o.letter == 'p');
    if numbers
        .filter_map(|o| o.value)
        .chain(target.port)
        .any(|p| p.parse::<u16>().is_err())
    {
        return None;
    }
    let (user, port) = login(&read, &target);
    let hostname = read
        .options
        .iter()
        .filter(|o| o.letter == 'o')
        .filter_map(|o| keyword(o.value?))
        // ssh keeps the first value it is given.
        .filter(|(key, _)| key.eq_ignore_ascii_case("hostname"))
        .find_map(|(_, v)| plain(v.trim_matches('"')));
    Some(Destination {
        host: plain(target.host)?,
        user: user.filter(|u| !u.contains(':')).map(str::to_owned),
        port: port.and_then(|p| p.parse().ok()),
        hostname,
    })
}

/// Whether `p` may be what `host` means: how rows are found, and what protects. Letter case,
/// the root dot and the way an address is written do not make another machine.
pub(crate) fn names(p: &Profile, host: &str) -> bool {
    let asked = machine(host);
    p.ssh_alias
        .as_deref()
        .is_some_and(|alias| machine(alias) == asked)
        || machine(&p.host) == asked
}

/// One way of writing each machine: an address in its usual form (IPv6 with its zone, and an
/// IPv4 address in any form `inet_aton` takes, which ssh does), else the name in lower case
/// without the root dot.
fn machine(name: &str) -> String {
    let name = name.trim_end_matches('.');
    let bare = name
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .unwrap_or(name);
    let (address, zone) = bare
        .split_once('%')
        .map_or((bare, None), |(a, z)| (a, Some(z)));
    if let Ok(v6) = address.parse::<std::net::Ipv6Addr>() {
        return match (zone, v6.to_ipv4_mapped()) {
            (None, Some(v4)) => v4.to_string(),
            (None, None) => v6.to_string(),
            (Some(zone), _) => format!("{v6}%{zone}"),
        };
    }
    inet_aton(bare).map_or_else(|| name.to_lowercase(), |v4| v4.to_string())
}

/// An IPv4 address as the C library reads it: one to four parts, each decimal, octal (`0…`) or
/// hexadecimal (`0x…`), the last filling the bytes that remain.
fn inet_aton(text: &str) -> Option<std::net::Ipv4Addr> {
    let number = |part: &str| {
        let (digits, radix) = match part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            Some(hex) => (hex, 16),
            None if part.len() > 1 && part.starts_with('0') => (&part[1..], 8),
            None => (part, 10),
        };
        let all_digits = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
        all_digits
            .then(|| u32::from_str_radix(digits, radix).ok())
            .flatten()
    };
    let parts: Vec<u32> = text.split('.').map(number).collect::<Option<_>>()?;
    let (&last, first) = parts.split_last()?;
    if first.len() > 3 || first.iter().any(|&p| p > 255) {
        return None;
    }
    let remaining = 32 - 8 * u32::try_from(first.len()).ok()?;
    if u64::from(last) >= 1 << remaining {
        return None;
    }
    let high = first
        .iter()
        .enumerate()
        .fold(0u32, |all, (i, &p)| all | p << (24 - 8 * i));
    Some(std::net::Ipv4Addr::from(high | last))
}

/// A `HostName` value as ssh reads it for the typed `host`: outer quotes are not part of it,
/// `%h` is the typed name and `%%` a percent sign. `None` for any other `%` token: what it
/// stands for is not known here.
fn host_name(value: &str, host: &str) -> Option<String> {
    let value = value.trim_matches('"');
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'h' => out.push_str(host),
            '%' => out.push('%'),
            _ => return None,
        }
    }
    Some(out)
}

/// Whether `p` is what `host` means as written. An ssh alias, and a bare word ssh could read as
/// one, keep their case; a dotted name or an address is DNS, which ignores it.
fn names_exactly(p: &Profile, host: &str) -> bool {
    let saved = p.host.trim_end_matches('.');
    // The root dot says nothing about which machine a DNS name is.
    let name = host.trim_end_matches('.');
    p.ssh_alias.as_deref() == Some(host)
        || saved == name
        || host.contains(['.', ':']) && saved.eq_ignore_ascii_case(name)
}

/// Saved for the same account and port as typed, where both say.
fn same_login(p: &Profile, d: &Destination) -> bool {
    (d.user.is_none() || p.user.is_none() || d.user == p.user)
        && d.port.is_none_or(|port| port == p.port.unwrap_or(22))
}

impl crate::runtime::Runtime {
    /// The saved hosts a typed destination means, each with its id, label and environment: by
    /// ssh alias or host name (and label with `by_label`) as written; only when none is, those
    /// that differ in case. A caller picks one only when the list holds exactly one.
    pub(crate) fn saved_matches(
        &self,
        d: &Destination,
        by_label: bool,
    ) -> Vec<(String, String, Option<String>)> {
        let labels = self.labels();
        let hosts = self.rx().hosts.locked();
        let near: Vec<&Profile> = hosts
            .profiles
            .iter()
            .filter(|p| same_login(p, d))
            .filter(|p| names(p, &d.host) || by_label && p.label.eq_ignore_ascii_case(&d.host))
            .collect();
        let named = |p: &&Profile| {
            by_label && (p.label == d.host || p.ssh_alias.as_deref() == Some(&d.host))
        };
        let mut picked: Vec<&Profile> = near.iter().copied().filter(named).collect();
        if picked.is_empty() {
            picked = near
                .iter()
                .copied()
                .filter(|p| names_exactly(p, &d.host))
                .collect();
        }
        if picked.is_empty() {
            picked = near;
        }
        picked
            .into_iter()
            .map(|p| {
                let env = crate::remote::environments::for_host(
                    &labels,
                    p.environment.as_deref(),
                    p.group.as_deref(),
                );
                (p.id.clone(), p.label.clone(), env)
            })
            .collect()
    }

    /// Whether the label, alias or address of the saved host `id` is `host` as typed, byte for
    /// byte. A DNS name in another case, or with its root dot, finds a host and is no such
    /// match: an ssh alias of that very spelling may name another machine.
    pub(crate) fn matched_as_written(&self, id: &str, host: &str, by_label: bool) -> bool {
        let hosts = self.rx().hosts.locked();
        hosts.profiles.iter().any(|p| {
            p.id == id
                && (by_label && p.label == host
                    || p.ssh_alias.as_deref() == Some(host)
                    || p.host == host)
        })
    }

    /// The protected label of any saved host on the machine a typed destination names. Another
    /// user or port is still that machine, so neither lifts the protection.
    pub(crate) fn protected_destination(&self, d: &Destination) -> Option<String> {
        let labels = self.labels();
        let found: Vec<String> = self
            .rx()
            .hosts
            .locked()
            .profiles
            .iter()
            .filter(|p| {
                names(p, &d.host)
                    || d.hostname
                        .as_deref()
                        .and_then(|h| host_name(h, &d.host))
                        .is_some_and(|h| names(p, &h))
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
    pub(crate) fn typed_destination(&self, d: &Destination) -> Value {
        let matches = self.saved_matches(d, false);
        // Two saved hosts for one destination: name neither.
        let label = match matches.as_slice() {
            [(_, label, _)] => Some(label.clone()),
            _ => None,
        };
        let environment = self
            .protected_destination(d)
            .or_else(|| matches.iter().find_map(|(.., env)| env.clone()));
        let mut to = json!({
            "destination": d.host,
            "saved_label": label,
            "environment": environment.map(|name| self.label_view(&name)),
        });
        // What a client needs to write the address again; a value that is not plain is left out.
        if let Some(user) = d.user.as_deref().filter(|u| valid_user(u)) {
            to["user"] = json!(user);
        }
        if let Some(port) = d.port.filter(|p| *p != 0) {
            to["port"] = json!(port);
        }
        to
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
        ] {
            assert_eq!(argv(a).unwrap().host, "prod", "{a:?}");
        }
        // The root dot is part of the name as written.
        assert_eq!(argv(&["ssh", "prod."]).unwrap().host, "prod.");
        for a in [
            &["ssh", "-o", "HostName=db.example", "jump"][..],
            &["ssh", "-oHostName db.example.", "jump"],
            &["ssh", "-o", "hostname = db.example", "jump"],
        ] {
            let d = argv(a).unwrap();
            assert_eq!(
                (
                    d.host.as_str(),
                    d.hostname.as_deref().map(|h| h.trim_end_matches('.'))
                ),
                ("jump", Some("db.example")),
                "{a:?}"
            );
        }
    }

    fn words(line: &str) -> Destination {
        destination(line).unwrap_or_else(|| panic!("{line}"))
    }

    #[test]
    fn user_and_port_are_the_first_value_given_wherever_it_stands() {
        for (line, user, port) in [
            ("ssh -o User=x me@h", Some("x"), None),
            ("ssh me@h -o User=x", Some("me"), None),
            ("ssh -l y me@h", Some("y"), None),
            ("ssh me@h -l y", Some("me"), None),
            ("ssh -l a -l b h", Some("a"), None),
            ("ssh -oUser=x -l y h", Some("x"), None),
            ("ssh -p 22 -o Port=2200 h", None, Some(22)),
            ("ssh -oPort=2200 -p 22 h", None, Some(2200)),
            ("ssh -p 2 ssh://u@h:9", Some("u"), Some(2)),
            ("ssh ssh://u@h:9 -p 2", Some("u"), Some(9)),
            // The first value cannot be read: nothing is said, never the next one.
            ("ssh -o User=a:b me@h", None, None),
            ("ssh -o Port=abc -p 22 h", None, None),
        ] {
            let d = words(line);
            assert_eq!((d.user.as_deref(), d.port), (user, port), "{line}");
            assert_eq!(d.host, "h", "{line}");
        }
    }

    #[test]
    fn options_never_lift_the_protection_of_a_machine() {
        let rt = crate::runtime::Runtime::new();
        rt.call(
            "host.add",
            json!({"label": "db", "host": "10.1.1.1", "user": "deploy", "port": 2200,
                "environment": "prod"}),
        )
        .unwrap();
        for line in [
            "ssh 10.1.1.1",
            "ssh -o User=other 10.1.1.1",
            "ssh -o User=a:b 10.1.1.1",
            "ssh -o Port=1 10.1.1.1",
            "ssh -o Port=abc 10.1.1.1",
            "ssh -l a -o User=deploy -p 9 10.1.1.1",
            "ssh -o HostName=10.1.1.1 jump",
            "ssh -o User=other -o HostName=10.1.1.1 -o Port=1 jump",
            "ssh -o HostName=$x -o HostName=10.1.1.1 jump",
        ] {
            let d = words(line);
            assert_eq!(
                rt.protected_destination(&d).as_deref(),
                Some("prod"),
                "{line}"
            );
            assert_eq!(
                rt.typed_destination(&d)["environment"]["name"],
                "prod",
                "{line}"
            );
        }
        // The saved host is named only for its own account and port.
        let label = |line: &str| rt.typed_destination(&words(line))["saved_label"].clone();
        assert_eq!(label("ssh -o User=deploy -o Port=2200 10.1.1.1"), "db");
        assert_eq!(label("ssh -o User=other -p 2200 10.1.1.1"), Value::Null);
        assert_eq!(label("ssh -oPort=1 10.1.1.1"), Value::Null);
    }

    fn saved(
        rt: &std::sync::Arc<crate::runtime::Runtime>,
        label: &str,
        host: &str,
        alias: Option<&str>,
    ) -> String {
        let v = rt
            .call("host.add", json!({"label": label, "host": host}))
            .unwrap();
        let id = v["host_id"].as_str().unwrap().to_owned();
        if let Some(alias) = alias {
            // Only an import sets an alias; written as one would leave it.
            let mut hosts = rt.rx().hosts.locked();
            let p = hosts.profiles.iter_mut().find(|p| p.id == id).unwrap();
            p.ssh_alias = Some(alias.to_owned());
        }
        id
    }

    #[test]
    fn a_typed_port_of_22_stays_apart_from_none() {
        let port = |line: &str| to(line).map(|d| d.2);
        assert_eq!(port("ssh -p 22 web"), Some(Some(22)));
        assert_eq!(port("ssh web"), Some(None));
    }

    /// A pasted command runs as written, so a saved host's label says nothing about it.
    #[test]
    fn a_command_is_never_read_as_the_host_labelled_by_its_destination() {
        let rt = crate::runtime::Runtime::new();
        let web = saved(&rt, "web", "10.0.0.2", None);
        let picked = |text: &str| {
            rt.call("host.read_address", json!({"text": text})).unwrap()["saved_host_id"].clone()
        };
        assert_eq!(picked("web"), web);
        for line in ["ssh -l deploy web", "ssh -p 22 web", "ssh web"] {
            assert_eq!(picked(line), Value::Null, "{line}");
        }
        assert_eq!(picked("ssh -l deploy 10.0.0.2"), web);
    }

    /// A host found by case alone is said to be a guess.
    #[test]
    fn read_address_says_whether_the_host_was_found_as_written() {
        let rt = crate::runtime::Runtime::new();
        saved(&rt, "Solo", "10.0.0.4", Some("Edge"));
        saved(&rt, "n", "Box.example", None);
        let said = |text: &str| {
            let reply = rt.call("host.read_address", json!({"text": text})).unwrap();
            (
                reply["saved_host_id"].is_string(),
                reply["saved_exact"].clone(),
            )
        };
        for text in ["Solo", "Edge", "10.0.0.4", "Box.example"] {
            assert_eq!(said(text), (true, json!(true)), "{text}");
        }
        // A DNS name in another case, or with its root dot, is found and said to be a guess.
        for text in ["solo", "edge", "box.example", "Box.example."] {
            assert_eq!(said(text), (true, json!(false)), "{text}");
        }
        assert_eq!(said("other"), (false, Value::Null));
    }

    #[test]
    fn a_saved_host_is_picked_exactly_else_only_when_one_differs_in_case() {
        let rt = crate::runtime::Runtime::new();
        let upper = saved(&rt, "Db", "10.0.0.1", None);
        let lower = saved(&rt, "db", "10.0.0.2", None);
        let alias = saved(&rt, "z", "10.0.0.3", Some("Edge"));
        let only = saved(&rt, "Solo", "10.0.0.4", None);
        let picked = |text: &str| {
            rt.call("host.read_address", json!({"text": text})).unwrap()["saved_host_id"].clone()
        };
        assert_eq!(picked("Db"), upper.as_str());
        assert_eq!(picked("db"), lower.as_str());
        assert_eq!(picked("DB"), Value::Null, "two differ only in case");
        assert_eq!(picked("Edge"), alias.as_str());
        assert_eq!(picked("edge"), alias.as_str(), "the only one");
        assert_eq!(picked("solo"), only.as_str());
        let long = "n".repeat(64);
        let id = saved(&rt, &long, "10.0.0.5", None);
        assert_eq!(picked(&long), id.as_str());
        assert_eq!(picked(&long[..63]), Value::Null);
    }

    #[test]
    fn the_row_names_the_saved_host_of_the_exact_alias() {
        let rt = crate::runtime::Runtime::new();
        saved(&rt, "upper", "10.0.0.1", Some("Web"));
        saved(&rt, "lower", "10.0.0.2", Some("web"));
        let label = |line: &str| rt.typed_destination(&words(line))["saved_label"].clone();
        assert_eq!(label("ssh Web"), "upper");
        assert_eq!(label("ssh web"), "lower");
        assert_eq!(label("ssh WEB"), Value::Null);
    }

    #[test]
    fn protection_ignores_the_case_of_an_alias() {
        let rt = crate::runtime::Runtime::new();
        let id = saved(&rt, "p", "10.0.0.9", Some("Prod-db"));
        rt.call("host.edit", json!({"host_id": id, "environment": "prod"}))
            .unwrap();
        for line in ["ssh Prod-db", "ssh PROD-DB", "ssh -o HostName=prod-db jump"] {
            let d = words(line);
            assert_eq!(
                rt.protected_destination(&d).as_deref(),
                Some("prod"),
                "{line}"
            );
        }
    }

    #[test]
    fn a_root_dot_does_not_lift_protection_or_hide_the_saved_host() {
        let rt = crate::runtime::Runtime::new();
        saved(&rt, "p", "db.example", None);
        let id = saved(&rt, "q", "10.0.0.9", Some("prod-db"));
        rt.call("host.edit", json!({"host_id": id, "environment": "prod"}))
            .unwrap();
        let p = rt.rx().hosts.locked().profiles[0].id.clone();
        rt.call("host.edit", json!({"host_id": p, "environment": "prod"}))
            .unwrap();
        for line in [
            "ssh db.example.",
            "ssh DB.example.",
            "ssh prod-db.",
            "ssh -o HostName=db.example. jump",
        ] {
            let d = words(line);
            assert_eq!(
                rt.protected_destination(&d).as_deref(),
                Some("prod"),
                "{line}"
            );
        }
        assert_eq!(
            rt.typed_destination(&words("ssh db.example."))["saved_label"],
            "p"
        );
        assert_eq!(
            rt.typed_destination(&words("ssh db.example."))["destination"],
            "db.example."
        );
    }
}
