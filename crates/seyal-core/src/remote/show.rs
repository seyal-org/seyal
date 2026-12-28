//! `connections.show`: asks the person's own window to show Quick Connect or the Connections
//! view. It changes nothing stored and contacts nothing.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::environments::same_group;
use super::profile::valid_jump;
use super::ssh_text;
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

const MAX_TEXT: usize = 256;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum View {
    Quick,
    Manage,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Page {
    Hosts,
    Favorites,
    Recent,
    Open,
    Kubernetes,
    Forwards,
    Keys,
    Activity,
    Agents,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Tab {
    Details,
    Forwards,
    Activity,
    Agents,
}

/// What the window is asked to show; only what was given is in the event.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Show {
    view: View,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<Page>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tab: Option<Tab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_host: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

/// What may stand in a line of search words, beside letters and digits.
const SEARCH_MARKS: &str = " ._-/";
/// What may stand in an address or ssh line, beside ASCII letters and digits: no quote, no
/// backslash and no blank but the space.
const LINE_MARKS: &str = " ._-@:[]/~=,%+";
const REFUSED: &str = "text may be search words, an address, or an ssh command with no password and only -p, -l, -J, -i, -F and -o Port, User or HostName; type anything else in the window";

/// Whether the text has a clean shape. The caller also refuses what any masker would change.
fn clean_text(text: &str) -> bool {
    let spaced = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::activity::redact(text) == spaced && (search_words(text) || ssh_line(text))
}

/// Words to search for: nothing that could be an `ssh` command or an option, and no `:` or `@`,
/// which only an address (`host:port`, IPv6, `user@host`) may hold.
fn search_words(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_alphanumeric() || SEARCH_MARKS.contains(c))
        && text.split(' ').all(|w| {
            !w.starts_with('-')
                && !w
                    .rsplit('/')
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case("ssh"))
        })
}

/// One address or `ssh` command that opens a shell, with every word checked on an allow list.
fn ssh_line(text: &str) -> bool {
    if !text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || LINE_MARKS.contains(c))
    {
        return false;
    }
    let Ok(address) = ssh_text::parse(text) else {
        return false;
    };
    let Ok(read) = ssh_text::scan(address.words.iter().map(String::as_str)) else {
        return false;
    };
    let target = read.target.and_then(ssh_text::split_target);
    !read.command
        && target.is_some_and(|t| t.user.as_deref().is_none_or(name) && machine(t.host))
        && read
            .options
            .iter()
            .all(|o| o.value.is_some_and(|v| clean_option(o.letter, v)))
}

fn clean_option(letter: char, value: &str) -> bool {
    let port = |p: &str| p.parse::<u16>().is_ok_and(|p| p != 0);
    match letter {
        'p' => port(value),
        'l' => name(value),
        'J' => valid_jump(value) && value.split(',').all(hop),
        'i' | 'F' => value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-/~%+".contains(c)),
        'o' => ssh_text::keyword(value).is_some_and(|(key, v)| {
            match key.to_ascii_lowercase().as_str() {
                "port" => port(v),
                "user" => name(v),
                "hostname" => machine(v),
                _ => false,
            }
        }),
        _ => false,
    }
}

/// A user name with no `:` or `=`.
fn name(user: &str) -> bool {
    user.chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-@+".contains(c))
}

/// A host name or address; with a `:` only an IPv6 address.
fn machine(host: &str) -> bool {
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if host.contains(':') {
        let address = host.split_once('%').map_or(host, |(a, _zone)| a);
        return address.parse::<std::net::Ipv6Addr>().is_ok();
    }
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// One jump host: `[user@]host[:port]`, with or without `ssh://`.
fn hop(hop: &str) -> bool {
    ssh_text::split_target(hop).is_some_and(|t| {
        let (host, port) = match (t.uri, t.host.rsplit_once(':')) {
            (false, Some((h, p))) if !h.contains(':') || h.ends_with(']') => (h, Some(p)),
            _ => (t.host, t.port),
        };
        t.user.as_deref().is_none_or(name)
            && machine(host)
            && port.is_none_or(|p| p.parse::<u16>().is_ok())
    })
}

impl Runtime {
    pub(super) fn connections_show(&self, p: Value) -> CallResult {
        // Authority comes before anything is looked at.
        if !super::open_typed::the_person_asks() {
            return Err(err(
                "denied",
                "only you can open Connections on your screen",
            ));
        }
        // A parse error would repeat the value it could not read.
        let mut a: Show = crate::runtime::params(p).map_err(|_| {
            err(
                "invalid_params",
                "connections.show takes view, host_id, page, tab, group, new_host and text, as documented",
            )
        })?;
        if a.tab.is_some() && a.host_id.is_none() {
            return Err(err("invalid_params", "tab needs host_id"));
        }
        if let Some(id) = &a.host_id {
            self.host(id)
                .map_err(|_| err("not_found", "no saved host has that id"))?;
        }
        if let Some(group) = a.group.take() {
            // Only a saved host's group, in its saved spelling.
            let saved = self
                .rx()
                .hosts
                .locked()
                .profiles
                .iter()
                .filter_map(|x| x.group.as_deref())
                .find(|g| same_group(g, group.trim()))
                .map(str::to_owned);
            a.group =
                Some(saved.ok_or_else(|| err("not_found", "no saved host is in that group"))?);
        }
        if let Some(text) = &a.text {
            if text.chars().count() > MAX_TEXT {
                return Err(err(
                    "invalid_params",
                    format!("text is at most {MAX_TEXT} characters"),
                ));
            }
            // Events reach every reader: what would be masked in one is refused, never sent
            // masked (an `ssh://user@host` URL is one such, a `privacy.config` pattern another).
            let sent = serde_json::Value::from(text.as_str());
            if !clean_text(text) || self.redact_value(&sent) != sent {
                return Err(err("invalid_params", REFUSED));
            }
        }
        let shown = serde_json::to_value(&a).map_err(|e| err("internal", e.to_string()))?;
        self.emit("connections.show", shown);
        Ok(json!({"shown": true}))
    }
}
