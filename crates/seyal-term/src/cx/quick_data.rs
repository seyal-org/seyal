//! What Core said, parsed into what Quick Connect lists. Every string is bounded and made
//! printable here.

use serde_json::Value;

use super::super::super::hosts::Host;
use super::super::super::panels::plain;
use crate::app::environment_tag::EnvTag;

/// A host remembered from an ssh line typed in a pane or an address opened here.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Typed {
    pub id: String,
    pub display: String,
    pub host: String,
    pub user: Option<String>,
    pub port: u16,
    pub key_name: Option<String>,
    /// The file name of a recorded config file.
    pub config_file: Option<String>,
    pub other_options: bool,
    /// Its line can be run again as it was.
    pub replay: bool,
    pub last_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct KubeRecent {
    pub context: String,
    pub namespace: Option<String>,
    pub last_ms: u64,
}

/// A concrete alias of the person's OpenSSH config that no saved host stands for.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ConfigHost {
    pub alias: String,
    /// `user@host[:port]`, and the jump host it goes through.
    pub address: String,
    /// No saved host stands for it.
    pub new: bool,
    /// The file it was read from, when that is not the default one ssh reads by itself.
    pub file: Option<String>,
}

/// An address or ssh line as `host.read_address` read it back.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Address {
    /// A pasted ssh command line rather than an address.
    pub command: bool,
    pub display: String,
    /// The parts the text gave.
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// The host reads as a machine's name: it has a `.` or a `:`.
    pub dotted: bool,
    /// It says nothing but user, host and port: a command with a key, a jump host or any other
    /// option is more than the machine it names.
    pub plain: bool,
    /// The `Read as` chips of a command.
    pub chips: Vec<String>,
    pub saved_host_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) enum Read {
    /// Nothing typed, or the answer is still to come.
    #[default]
    Nothing,
    Is(Address),
    /// Core's words for why it is not an address.
    Refused(String),
}

#[derive(Clone, Default)]
pub(in crate::app) struct Data {
    pub hosts: Vec<Host>,
    pub typed: Vec<Typed>,
    pub kube: Vec<KubeRecent>,
    /// Environment labels of Kubernetes contexts.
    pub contexts: Vec<(String, EnvTag)>,
    pub config: Vec<ConfigHost>,
    /// The config file that was read, home shown as `~`.
    pub config_path: String,
    pub reading_config: bool,
    /// Why the saved hosts could not be read: nothing is said to be missing then.
    pub unread: Option<String>,
    pub workspaces: usize,
    /// A scope pill (or the offer of one) narrows the list to saved hosts.
    pub only: Option<super::Only>,
    /// Core's commands about hosts that match the typed word.
    pub commands: Vec<super::Command>,
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(crate::app::panels::path)
        .filter(|s| !s.is_empty())
}

fn port_of(value: &Value) -> Option<u16> {
    value.as_u64().and_then(|p| u16::try_from(p).ok())
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

pub(in crate::app) fn typed_from(reply: &Value) -> Vec<Typed> {
    reply["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some(Typed {
                id: text(&h["id"])?,
                display: text(&h["display"])?,
                host: text(&h["host"]).unwrap_or_default(),
                user: text(&h["user"]),
                port: port_of(&h["port"]).unwrap_or(22),
                key_name: text(&h["key_name"]),
                config_file: text(&h["config_file"]).map(|p| file_name(&p)),
                other_options: h["other_options"] == true,
                replay: super::super::hosts::replayable(h),
                last_ms: h["last_ms"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// `kube.contexts`' `recent`.
pub(in crate::app) fn recent_contexts(reply: &Value) -> Vec<KubeRecent> {
    let listed = |name: &Value, usable: bool| {
        reply["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["name"] == *name && c["unusable"].is_null() == usable)
    };
    reply["recent"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter(|c| !listed(&c["context"], false) || listed(&c["context"], true))
        .filter_map(|c| {
            Some(KubeRecent {
                context: text(&c["context"])?,
                namespace: text(&c["namespace"]),
                last_ms: c["last_ms"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// The labels `connections.environments` assigns to Kubernetes contexts.
pub(in crate::app) fn context_labels(reply: &Value) -> Vec<(String, EnvTag)> {
    reply["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|label| {
            let tag = crate::app::environment_tag::parse(label);
            label["contexts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |c| Some((text(c)?, tag.clone()?)))
        })
        .collect()
}

/// The hosts a dry run of `host.import_ssh_config` lists; entries ssh could not read are not.
pub(in crate::app) fn config_from(reply: &Value) -> Vec<ConfigHost> {
    // As Core does for a saved host: the default file needs no `-F`, which would also skip the
    // system-wide config.
    let default = std::env::var("HOME")
        .ok()
        .map(|home| format!("{}/.ssh/config", home.trim_end_matches('/')));
    let file = reply["path"]
        .as_str()
        .filter(|path| !path.is_empty() && Some(*path) != default.as_deref());
    reply["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["status"] != "skipped")
        .filter_map(|c| {
            let alias = text(&c["alias"])?;
            let e = &c["effective"];
            let mut address = text(&e["hostname"]).unwrap_or_else(|| alias.clone());
            if let Some(user) = text(&e["user"]) {
                address = format!("{user}@{address}");
            }
            if let Some(port) = e["port"].as_u64().filter(|p| *p != 22 && *p != 0) {
                address = format!("{address}:{port}");
            }
            if let Some(jump) = text(&e["proxy_jump"]).filter(|j| j != "none") {
                address = format!("{address} \u{b7} through {jump}");
            }
            Some(ConfigHost {
                file: file.map(str::to_owned),
                new: c["status"] == "new",
                alias,
                address,
            })
        })
        .take(256)
        .collect()
}

/// `path` with the person's home shown as `~`.
pub(in crate::app) fn home_as_tilde(path: &str, home: Option<&str>) -> String {
    match home
        .filter(|h| !h.is_empty() && *h != "/")
        .and_then(|h| path.strip_prefix(h))
    {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// A `host.read_address` reply.
pub(in crate::app) fn address_from(reply: &Value) -> Read {
    if let Some(error) = reply.get("error") {
        return Read::Refused(plain(error["message"].as_str().unwrap_or(""), 200));
    }
    let Some(display) = text(&reply["display"]) else {
        return Read::Nothing;
    };
    let mut chips = Vec::new();
    for (word, key) in [("user", "user"), ("host", "host")] {
        if let Some(value) = text(&reply[key]) {
            chips.push(format!("{word} {value}"));
        }
    }
    if let Some(port) = reply["port"].as_u64() {
        chips.push(format!("port {port}"));
    }
    if let Some(key) = text(&reply["key_name"]) {
        chips.push(format!("key {key}"));
    }
    // The jump host is what the connection goes through: a person checks it before running.
    if let Some(jump) = text(&reply["jump"]) {
        chips.push(format!("through {jump}"));
    }
    match reply["other_count"].as_u64().unwrap_or(0) {
        0 => {}
        1 => chips.push("and 1 other option".to_owned()),
        n => chips.push(format!("and {n} other options")),
    }
    Read::Is(Address {
        command: reply["kind"] == "command",
        host: text(&reply["host"]).unwrap_or_default(),
        user: text(&reply["user"]),
        port: port_of(&reply["port"]),
        plain: reply["kind"] != "command"
            || ["identity_file", "config_file", "jump"]
                .iter()
                .all(|key| reply[*key].is_null())
                && reply["other_count"].as_u64().unwrap_or(0) == 0
                && reply["remote_command"] != true,
        dotted: text(&reply["host"]).is_some_and(|h| h.contains(['.', ':'])),
        display,
        chips,
        saved_host_id: text(&reply["saved_host_id"]),
    })
}
