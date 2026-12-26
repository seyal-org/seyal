//! The hosts a person reached by typing `ssh`, kept on this computer in `typed-hosts.json` so
//! Quick Connect can offer them again. Only the user, host, port, jump host and the paths of a key
//! or config file are kept: never an option value, a remote command, the environment or a
//! password. Every entry is checked again when the file is loaded, so an `ssh` is never built from
//! a word that was not checked, whoever edited the file.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ssh_text::{Destination, plain_name};
use crate::proto::ErrorBody;
use crate::runtime::{CallResult, Runtime, err};
use crate::security::token;
use crate::sync::LockExt;

pub(crate) const FILE: &str = "typed-hosts.json";
const VERSION: u64 = 1;
const MAX_ENTRIES: usize = 50;
/// Running ssh processes already noted; cleared when full.
const MAX_NOTED: usize = 256;
const MAX_PATH: usize = 1024;

/// Where a typed `ssh` went: what is compared, kept and replayed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Route {
    #[serde(default)]
    pub user: Option<String>,
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub jump: Option<String>,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub config_file: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    #[serde(flatten)]
    pub route: Route,
    /// The command line had options or a remote command that are not kept.
    #[serde(default)]
    pub other_options: bool,
    #[serde(default)]
    pub first_ms: u64,
    #[serde(default)]
    pub last_ms: u64,
}

/// A path kept or replayed: absolute, bounded and printable.
pub(crate) fn valid_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= MAX_PATH && !p.chars().any(crate::activity::is_unsafe_char)
}

pub(crate) fn valid_host(h: &str) -> bool {
    !h.starts_with('-') && plain_name(h).as_deref() == Some(h)
}

impl Route {
    pub(crate) fn valid(&self) -> bool {
        use super::profile::{valid_jump, valid_user};
        valid_host(&self.host)
            && self.user.as_deref().is_none_or(valid_user)
            && self.port != Some(0)
            && self.jump.as_deref().is_none_or(valid_jump)
            && self.identity_file.as_deref().is_none_or(valid_path)
            && self.config_file.as_deref().is_none_or(valid_path)
    }

    fn same(&self, o: &Route) -> bool {
        self.host.eq_ignore_ascii_case(&o.host)
            && (&self.user, self.port, &self.jump) == (&o.user, o.port, &o.jump)
            && (&self.identity_file, &self.config_file) == (&o.identity_file, &o.config_file)
    }

    /// `[user@]host[:port]`; the port only when it is not 22.
    pub(crate) fn display(&self) -> String {
        let user = self.user.as_ref().map(|u| format!("{u}@"));
        let user = user.unwrap_or_default();
        match self.port.filter(|p| *p != 22) {
            Some(port) if self.host.contains(':') => format!("{user}[{}]:{port}", self.host),
            Some(port) => format!("{user}{}:{port}", self.host),
            None => format!("{user}{}", self.host),
        }
    }

    /// The words for ssh, built from the kept fields only.
    pub(crate) fn words(&self) -> Vec<String> {
        let port = self.port.map(|p| p.to_string());
        let mut words: Vec<String> = [
            ("-p", port.as_ref()),
            ("-l", self.user.as_ref()),
            ("-i", self.identity_file.as_ref()),
            ("-F", self.config_file.as_ref()),
            ("-J", self.jump.as_ref()),
        ]
        .into_iter()
        .filter_map(|(flag, value)| Some([flag.to_owned(), value?.clone()]))
        .flatten()
        .collect();
        words.push("--".into());
        words.push(self.host.clone());
        words
    }

    pub(crate) fn destination(&self) -> Destination {
        Destination {
            host: self.host.clone(),
            user: self.user.clone(),
            port: self.port,
            hostname: None,
        }
    }

    fn key_name(&self) -> Option<String> {
        let file = Path::new(self.identity_file.as_deref()?).file_name()?;
        Some(file.to_string_lossy().into_owned())
    }
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("t_").is_some_and(|hex| {
        hex.len() == 12 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The entries in memory and why the file is not written, if it is not.
#[derive(Default)]
pub(crate) struct TypedHosts {
    path: Option<PathBuf>,
    /// Newest `last_ms` first.
    entries: Vec<Entry>,
    frozen: Option<String>,
    /// The ssh processes already noted: pid and start second divided by four.
    noted: HashSet<(i32, u64)>,
}

impl TypedHosts {
    /// Only a missing file means "none". One that cannot be read or was written by a newer
    /// version is left as it is; one that is not this format is set aside whole.
    pub(crate) fn load(dir: Option<&Path>, handed_off: Option<&str>) -> TypedHosts {
        let mut out = TypedHosts {
            path: dir.map(|d| d.join(FILE)),
            ..Default::default()
        };
        out.read();
        if let Some(why) = handed_off {
            out.freeze(why);
        }
        out
    }

    fn read(&mut self) {
        let Some(path) = &self.path else { return };
        let bytes = match crate::private::read_bounded(path, crate::private::MAX_STATE_BYTES) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.frozen = Some(format!(
                    "{FILE} is unreadable ({:?}); left untouched",
                    e.kind()
                ));
                return;
            }
        };
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if value["version"].as_u64().is_some_and(|v| v > VERSION) {
            self.frozen = Some(format!(
                "{FILE} was written by a newer version; left untouched"
            ));
            return;
        }
        let (true, Some(hosts)) = (value["version"] == VERSION, value["hosts"].as_array()) else {
            if crate::private::set_aside(path, "corrupt").is_err() {
                self.frozen = Some(format!("{FILE} is unreadable and could not be set aside"));
            }
            return;
        };
        let mut seen = HashSet::new();
        self.entries = hosts
            .iter()
            .filter_map(|h| Entry::deserialize(h).ok())
            .filter(|e| valid_id(&e.id) && e.route.valid() && seen.insert(e.id.clone()))
            .collect();
        order(&mut self.entries);
    }

    pub(crate) fn freeze(&mut self, reason: &str) {
        self.frozen.get_or_insert_with(|| reason.into());
    }

    pub(crate) fn thaw(&mut self, reason: &str) {
        if self.frozen.as_deref() == Some(reason) {
            self.frozen = None;
        }
    }

    /// Writes `next` and only then holds it, so a failed write changes nothing.
    fn commit(&mut self, next: Vec<Entry>) -> Result<(), ErrorBody> {
        crate::runtime::refuse_if_handed_off(&self.frozen)?;
        if let Some(why) = &self.frozen {
            return Err(err("io", why.clone()));
        }
        if let Some(path) = &self.path {
            let file = json!({"version": VERSION, "hosts": next});
            let bytes = serde_json::to_vec_pretty(&file).map_err(|e| err("io", e.to_string()))?;
            crate::private::write_durable(path, &bytes).map_err(|e| {
                err(
                    "io",
                    format!("{FILE} could not be written ({:?})", e.kind()),
                )
            })?;
        }
        self.entries = next;
        Ok(())
    }

    /// Whether this running process was already noted; notes it. The start second of one process
    /// is read with up to 2 s of error.
    pub(crate) fn already_noted(&mut self, pid: i32, started: u64) -> bool {
        let near = started.saturating_sub(2) / 4..=(started + 2) / 4;
        if near.into_iter().any(|at| self.noted.contains(&(pid, at))) {
            return true;
        }
        if self.noted.len() >= MAX_NOTED {
            self.noted.clear();
        }
        self.noted.insert((pid, started / 4));
        false
    }

    /// Adds the route, or moves the entry that already has it to the front.
    pub(crate) fn note(&mut self, route: Route, other_options: bool, now: u64) {
        let mut next = self.entries.clone();
        match next.iter().position(|e| e.route.same(&route)) {
            Some(at) => {
                let mut entry = next.remove(at);
                entry.last_ms = now;
                entry.other_options |= other_options;
                next.insert(0, entry);
            }
            None => {
                let Ok(hex) = token::random_hex(6) else {
                    return;
                };
                next.insert(
                    0,
                    Entry {
                        id: format!("t_{hex}"),
                        route,
                        other_options,
                        first_ms: now,
                        last_ms: now,
                    },
                );
            }
        }
        order(&mut next);
        // A frozen or unwritable store drops the record: nothing may fail `panel.state`.
        let _ = self.commit(next);
    }

    fn touch(&mut self, id: &str, now: u64) {
        let mut next = self.entries.clone();
        if let Some(e) = next.iter_mut().find(|e| e.id == id) {
            e.last_ms = now;
            order(&mut next);
            let _ = self.commit(next);
        }
    }
}

fn order(entries: &mut Vec<Entry>) {
    entries.sort_by_key(|e| std::cmp::Reverse(e.last_ms));
    entries.truncate(MAX_ENTRIES);
}

fn view(e: &Entry) -> Value {
    let r = &e.route;
    json!({"id": e.id, "display": r.display(), "user": r.user, "host": r.host, "port": r.port,
        "jump": r.jump, "identity_file": r.identity_file, "key_name": r.key_name(),
        "config_file": r.config_file, "other_options": e.other_options, "last_ms": e.last_ms})
}

impl Runtime {
    /// `connections.remember_typed`: off records nothing and hides what was remembered.
    pub(crate) fn remembers_typed(&self) -> bool {
        self.settings
            .locked()
            .get("connections.remember_typed")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    pub(super) fn host_typed_list(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct None {}
        if !p.is_null() {
            let None {} = crate::runtime::params(p)?;
        }
        if !self.remembers_typed() {
            return Ok(json!({"enabled": false, "hosts": []}));
        }
        let typed = self.rx().typed.locked();
        let hosts: Vec<Value> = typed.entries.iter().map(view).collect();
        let mut reply = json!({"enabled": true, "hosts": hosts});
        if let Some(why) = &typed.frozen {
            reply["frozen"] = json!(why);
        }
        Ok(reply)
    }

    pub(super) fn host_typed_remove(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Remove {
            id: Option<String>,
            all: Option<bool>,
        }
        let a: Remove = crate::runtime::params(p)?;
        let mut typed = self.rx().typed.locked();
        let mut next = typed.entries.clone();
        match (a.id, a.all) {
            (Some(id), None) => {
                next.retain(|e| e.id != id);
                if next.len() == typed.entries.len() {
                    // A frozen store says why before it says the id is unknown.
                    typed.commit(next)?;
                    return Err(err("not_found", "no remembered host with that id"));
                }
            }
            (None, Some(true)) => next.clear(),
            _ => {
                return Err(err("invalid_params", "give exactly one of id or all:true"));
            }
        }
        let removed = typed.entries.len() - next.len();
        typed.commit(next)?;
        Ok(json!({"removed": removed}))
    }

    /// The entry `remote.open_typed {typed_id}` names; hidden entries cannot be opened.
    pub(super) fn typed_entry(&self, id: &str) -> Result<Entry, ErrorBody> {
        self.remembers_typed()
            .then(|| {
                let typed = self.rx().typed.locked();
                typed.entries.iter().find(|e| e.id == id).cloned()
            })
            .flatten()
            .ok_or_else(|| err("not_found", "no remembered host with that id"))
    }

    /// The command line `remote.open_typed {typed_id}` ran, for the activity record.
    pub(super) fn typed_command(&self, id: &str) -> String {
        self.typed_entry(id).map_or_else(
            |_| "interactive ssh session".into(),
            |e| {
                let words = e.route.words();
                let words = words.iter().map(String::as_str);
                super::ssh_text::masked(std::iter::once("ssh").chain(words))
            },
        )
    }

    /// Moves an entry that was just opened to the front.
    pub(super) fn typed_opened(&self, id: &str) {
        self.rx()
            .typed
            .locked()
            .touch(id, crate::platform::now_ms());
    }
}

#[cfg(test)]
mod tests;
