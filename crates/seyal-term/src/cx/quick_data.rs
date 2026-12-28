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
    /// The port typed; none typed is not the same as 22 typed.
    pub port: Option<u16>,
    pub key_name: Option<String>,
    /// The file name of a recorded config file.
    pub config_file: Option<String>,
    /// The recorded config file whole, and the rest of the route: what saving it carries.
    pub config_path: Option<String>,
    pub identity_file: Option<String>,
    pub jump: Option<String>,
    pub hostname: Option<String>,
    pub other_options: bool,
    /// Its line can be run again as it was.
    pub replay: bool,
    pub last_ms: u64,
}

impl Data {
    /// Whether the list may name Kubernetes contexts: a pill over hosts does not.
    pub(in crate::app) fn names_contexts(&self) -> bool {
        self.only.is_none_or(|only| only == super::Only::UnderOffer)
    }
}

impl Typed {
    /// The address as a row shows it: a port typed as 22 is said.
    pub(in crate::app) fn shown(&self) -> String {
        if self.port != Some(22) {
            return self.display.clone();
        }
        let user = self.user.as_deref().map(|u| format!("{u}@"));
        let user = user.unwrap_or_default();
        if self.host.contains(':') {
            format!("{user}[{}]:22", self.host)
        } else {
            format!("{user}{}:22", self.host)
        }
    }

    pub(in crate::app) fn port_or_default(&self) -> u16 {
        self.port.unwrap_or(22)
    }

    /// Whether the saved host of a `host.list` row keeps all of the entry: it goes the same way,
    /// the command said nothing else and can be run again as it was. Only then is the entry
    /// done with.
    pub(in crate::app) fn all_kept_by(&self, row: &Value) -> bool {
        !self.other_options && self.replay && self.route().is_saved_as(row)
    }

    pub(in crate::app) fn route(&self) -> Route<'_> {
        Route {
            user: self.user.as_deref(),
            host: &self.host,
            port: self.port,
            jump: self.jump.as_deref(),
            identity_file: self.identity_file.as_deref(),
            config_file: self.config_path.as_deref(),
            hostname: self.hostname.as_deref(),
        }
    }
}

/// Where a remembered or running ssh goes, field by field.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct Route<'a> {
    pub user: Option<&'a str>,
    pub host: &'a str,
    pub port: Option<u16>,
    pub jump: Option<&'a str>,
    pub identity_file: Option<&'a str>,
    pub config_file: Option<&'a str>,
    pub hostname: Option<&'a str>,
}

impl Route<'_> {
    /// Whether a user, a host and a port say all of it.
    fn address_only(&self) -> bool {
        [
            self.jump,
            self.identity_file,
            self.config_file,
            self.hostname,
        ]
        .iter()
        .all(Option::is_none)
    }

    /// The route as New Host reads it: an address, else the ssh line that says every field.
    /// A port that was typed stays, 22 too.
    pub(in crate::app) fn line(&self) -> String {
        if self.address_only() {
            let user = self.user.map(|u| format!("{u}@")).unwrap_or_default();
            return match self.port {
                Some(port) if self.host.contains(':') => format!("{user}[{}]:{port}", self.host),
                Some(port) => format!("{user}{}:{port}", self.host),
                None => format!("{user}{}", self.host),
            };
        }
        let quoted = |word: &str| {
            let plain = |c: char| c.is_alphanumeric() || "/._-~@%+=:,".contains(c);
            if !word.is_empty() && word.chars().all(plain) {
                word.to_owned()
            } else {
                format!("'{}'", word.replace('\'', "'\\''"))
            }
        };
        let port = self.port.map(|p| p.to_string());
        let hostname = self.hostname.map(|h| format!("HostName={h}"));
        let mut line = "ssh".to_owned();
        for (flag, value) in [
            ("-p", port.as_deref()),
            ("-l", self.user),
            ("-i", self.identity_file),
            ("-J", self.jump),
            ("-F", self.config_file),
            ("-o", hostname.as_deref()),
        ] {
            if let Some(value) = value {
                line.push_str(&format!(" {flag} {}", quoted(value)));
            }
        }
        format!("{line} {}", quoted(self.host))
    }

    /// Whether the saved host of a `host.list` row goes exactly this way. One imported from a
    /// config goes through its alias: that alias as written, never the address it resolves to,
    /// and only from the file ssh reads by itself.
    pub(in crate::app) fn is_saved_as(&self, row: &Value) -> bool {
        let by_itself = || {
            let home = std::env::var("HOME").ok();
            let default = home.map(|h| format!("{}/.ssh/config", h.trim_end_matches('/')));
            row["source"]
                .as_str()
                .is_none_or(|file| Some(file) == default.as_deref())
        };
        let target = match row["ssh_alias"].as_str() {
            Some(alias) => by_itself().then_some(alias),
            None => row["host"].as_str(),
        };
        self.config_file.is_none()
            && self.hostname.is_none()
            && target == Some(self.host)
            && row["user"].as_str() == self.user
            && row["port"].as_u64() == self.port.map(u64::from)
            && row["identity_file"].as_str() == self.identity_file
            && row["proxy_jump"].as_str() == self.jump
    }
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
    /// Core found that host by what was written, not by case alone. An older Core says
    /// nothing, which is read as case.
    pub saved_exact: bool,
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
    /// The config read has answered, a failure too; until then it is unread, not empty.
    pub config_read: bool,
    /// The same for the recent contexts.
    pub contexts_read: bool,
    /// The remembered entries, or the saved hosts, could not be read and are to be read again.
    pub typed_unread: bool,
    pub hosts_unread: bool,
    /// Names that exist and are not listed, because they cannot be used as written: no name
    /// differing from one only in case is taken for it.
    pub barred_config: Vec<String>,
    pub barred_typed: Vec<String>,
    pub barred_contexts: Vec<String>,
    /// Every context of the kubeconfig, listed by name or not: a text that is one of these is
    /// not only an address.
    pub context_names: Vec<KubeRecent>,
    /// The text whose Return stopped waiting for the contexts.
    pub contexts_late: Option<String>,
    /// The last config read was too large to be sent: what the file holds is not known.
    pub config_cut: bool,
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
        .filter(|h| {
            crate::app::panels::intact(
                h,
                &[
                    "id",
                    "display",
                    "host",
                    "user",
                    "jump",
                    "identity_file",
                    "config_file",
                    "hostname",
                ],
            )
        })
        .filter_map(|h| {
            Some(Typed {
                id: text(&h["id"])?,
                display: text(&h["display"])?,
                host: text(&h["host"]).unwrap_or_default(),
                user: text(&h["user"]),
                port: port_of(&h["port"]),
                key_name: text(&h["key_name"]),
                config_file: text(&h["config_file"]).map(|p| file_name(&p)),
                config_path: text(&h["config_file"]),
                identity_file: text(&h["identity_file"]),
                jump: text(&h["jump"]),
                hostname: text(&h["hostname"]),
                other_options: h["other_options"] == true,
                replay: super::super::hosts::replayable(h),
                last_ms: h["last_ms"].as_u64().unwrap_or(0),
            })
        })
        .take(256)
        .collect()
}

/// `kube.contexts`' `recent`.
pub(in crate::app) fn all_contexts(reply: &Value) -> Vec<KubeRecent> {
    reply["contexts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(KubeRecent {
                context: text(&c["name"])?,
                namespace: text(&c["namespace"]),
                last_ms: 0,
            })
        })
        .collect()
}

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
        .filter(|c| crate::app::panels::intact(c, &["context", "namespace"]))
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

/// The most config hosts listed: as many aliases as Core lists of one file.
pub(in crate::app) const CONFIG_MOST: usize = 1024;

/// What to show of a candidate: what its own `Host` block says, which decides nothing.
fn shown(candidate: &Value) -> &Value {
    match candidate.get("written") {
        Some(written) => written,
        None => &candidate["effective"],
    }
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
        .filter(|c| {
            crate::app::panels::intact(c, &["alias"])
                && crate::app::panels::intact(shown(c), &["hostname", "user", "proxy_jump"])
        })
        .filter_map(|c| {
            let alias = text(&c["alias"])?;
            let e = shown(c);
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
        .take(CONFIG_MOST)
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
    if !crate::app::panels::intact(reply, &["display", "host", "user", "jump"]) {
        return Read::Refused("It holds characters that cannot be shown.".to_owned());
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
    // Another config file, and a command after the destination, change what runs.
    if let Some(file) = text(&reply["config_file"]) {
        let leaf = file.rsplit('/').next().unwrap_or(&file);
        chips.push(format!("config {leaf}"));
    }
    if reply["remote_command"] == true {
        chips.push("runs a command".to_owned());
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
        saved_exact: reply["saved_exact"] == true,
    })
}

/// The names of the entries under `list` that [`config_from`], [`typed_from`] or
/// [`recent_contexts`] leave out.
pub(in crate::app) fn left_out(reply: &Value, list: &str, key: &str, kept: &[&str]) -> Vec<String> {
    reply[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry[key].as_str())
        .filter(|name| !kept.contains(name))
        .map(str::to_owned)
        .collect()
}
