//! The SSH keys as the Connections view lists them (CONN-010): the keys in the key folder, which
//! of them an agent holds, and which saved hosts use them.
//!
//! Everything shown is what `sshkey.list` says, which runs local tools only. Load Key and Create
//! Key open a pane that runs the person's own `ssh-add` or `ssh-keygen`, where they answer its
//! prompts; Seyal never sees a passphrase.

use serde_json::{Value, json};

use super::panels;

// ---------------------------------------------------------------- what Core says

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Passphrase {
    Set,
    None,
    Unknown,
}

/// One key as `sshkey.list` reports it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct KeyRow {
    /// The private key's path, as Add to Agent takes it.
    pub file: String,
    pub name: String,
    pub kind: Option<String>,
    /// Core reported a companion .pub file. Copy asks Core to validate and read it.
    pub public_ready: bool,
    pub public_copy_unavailable: Option<String>,
    pub in_agent: bool,
    pub passphrase: Passphrase,
    /// Saved hosts that use the key.
    pub hosts: usize,
    /// The labels of those hosts, as Core names them; empty when it names none.
    pub servers: Vec<String>,
    /// Which hosts use it was not asked, so nothing is said of that.
    pub usage_unasked: bool,
    /// No agent holding it was found, but not every agent could be asked about it.
    pub agents_unread: bool,
    /// Some saved host's settings were not read, so it may use this key.
    pub hosts_unread: bool,
}

/// One line of the agent summary.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AgentLine {
    pub text: String,
    /// An agent that is up and holds keys wears a filled dot.
    pub up: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct KeyList {
    pub dir: String,
    pub keys: Vec<KeyRow>,
    pub omitted: usize,
    /// Keys whose path cannot be used as written.
    pub unshown: usize,
    /// Keys a saved host's SSH config names with a path too long to list.
    pub path_omitted: bool,
    pub agents: Vec<AgentLine>,
}

/// How many server names a key's line lists before it says how many more there are.
const SERVERS_SHOWN: usize = 3;

fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

/// The folder with the home directory written as `~`, as the person knows it.
fn home_relative(dir: &str) -> String {
    match std::env::var("HOME") {
        Ok(home)
            if !home.is_empty() && dir.strip_prefix(&home).is_some_and(|r| r.starts_with('/')) =>
        {
            format!("~{}", &dir[home.len()..])
        }
        _ => dir.to_owned(),
    }
}

fn agent_line(agent: &Value) -> AgentLine {
    let count = agent["keys"].as_array().map_or(0, Vec::len);
    let external = agent["source"].as_str() == Some("ssh_config");
    let prefix = match agent["socket"].as_str().filter(|_| external) {
        Some(socket) => format!(
            "Agent {} (ssh config)",
            panels::plain(&base_name(socket), 40)
        ),
        None => "Agent".to_owned(),
    };
    let (text, up) = match agent["state"].as_str() {
        Some("running") => (
            format!(
                "{prefix}: {count} key{} loaded",
                if count == 1 { "" } else { "s" }
            ),
            true,
        ),
        Some("empty") => (format!("{prefix}: no keys loaded"), false),
        Some("not_configured") if !external => ("No agent configured".to_owned(), false),
        Some("not_configured") => (format!("{prefix}: not configured"), false),
        Some("not_checked") => (
            format!("{prefix}: not checked (listing took too long)"),
            false,
        ),
        _ => (format!("{prefix}: not running"), false),
    };
    AgentLine { text, up }
}

/// Said where a running service from before `usage: false` refused the list.
pub(super) const OLD_SERVICE: &str = "The running service is older than this window: it cannot \
    list keys without running ssh for each saved host.";

/// Why the keys could not be listed, in words that say what is so.
pub(super) fn list_failed(error: &Value) -> String {
    match error["code"].as_str() {
        Some("invalid_params") => OLD_SERVICE.to_owned(),
        _ => panels::plain(error["message"].as_str().unwrap_or(""), 200),
    }
}

pub(super) fn parse_list(reply: &Value) -> KeyList {
    let mut unshown = 0;
    let any = |list: &str, test: fn(&Value) -> bool| {
        reply[list].as_array().into_iter().flatten().any(test)
    };
    let hosts_unread = any("hosts", |host| host["checked"] == false);
    // An incomplete listing may have left an agent unasked: one that did not answer in time, or
    // one only an unread host's settings name.
    let incomplete = reply["incomplete"] == true;
    let agents_unread = any("agents", |agent| {
        matches!(agent["state"].as_str(), Some("not_checked" | "unreachable"))
    }) || incomplete && hosts_unread;
    let keys = reply["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|key| {
            let usable = crate::app::panels::intact(key, &["file"]);
            unshown += usize::from(!usable);
            usable
        })
        .filter_map(|key| {
            let file = crate::app::panels::path(key["file"].as_str()?);
            Some(KeyRow {
                name: panels::plain(&base_name(&file), 80),
                file,
                kind: key["type"].as_str().map(|kind| panels::plain(kind, 32)),
                public_ready: key["public_file"].as_str().is_some_and(|s| !s.is_empty())
                    && key["public_copy_unavailable"].as_str().is_none(),
                public_copy_unavailable: key["public_copy_unavailable"]
                    .as_str()
                    .map(|reason| panels::plain(reason, 160)),
                in_agent: key["in_agent"].as_bool().unwrap_or(false),
                passphrase: match key["passphrase"].as_str() {
                    Some("set") => Passphrase::Set,
                    Some("none") => Passphrase::None,
                    _ => Passphrase::Unknown,
                },
                hosts: key["hosts"].as_array().map_or(0, Vec::len),
                servers: key["hosts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|host| host["label"].as_str())
                    .map(|label| panels::plain(label, 40))
                    .collect(),
                // Without the key's own line no agent's keys can be matched against it.
                agents_unread: agents_unread || key["fingerprint"].is_null(),
                hosts_unread,
                usage_unasked: reply["usage"] == false,
            })
        })
        .collect();
    KeyList {
        dir: home_relative(&panels::plain(reply["dir"].as_str().unwrap_or(""), 200)),
        keys,
        unshown,
        omitted: reply["omitted"].as_u64().unwrap_or(0) as usize,
        path_omitted: reply["hosts"].as_array().into_iter().flatten().any(|host| {
            host["identity_files_omitted"].as_u64().unwrap_or(0) > 0
                || host["identity_agent_omitted"] == true
        }),
        agents: reply["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .map(agent_line)
            .collect(),
    }
}

/// The calls a row's action and Create SSH Key make. `keychain` is macOS only.
pub(super) fn add_to_agent_call(file: &str, pane: &str, keychain: bool) -> (&'static str, Value) {
    let mut params = json!({"file": file, "pane": pane, "placement": "split", "dir": "right"});
    if keychain {
        params["keychain"] = json!(true);
    }
    ("sshkey.add_to_agent", params)
}

pub(super) fn generate_call(pane: &str) -> (&'static str, Value) {
    (
        "sshkey.generate",
        json!({"pane": pane, "placement": "split", "dir": "right"}),
    )
}

// ---------------------------------------------------------------- the page's words

/// The word beside a key's name on the SSH Keys page.
pub(super) fn state_word(key: &KeyRow) -> &'static str {
    match (key.in_agent, key.passphrase) {
        (true, _) => "Loaded",
        (false, Passphrase::None) => "No passphrase",
        (false, _) if key.agents_unread => "Not known",
        (false, _) => "Not loaded",
    }
}

/// The servers that use a key by name: `staging-web, orders-db, orders-api, +1 more`. Empty when
/// Core named none (no host uses it, or usage was not asked).
pub(super) fn servers_words(key: &KeyRow) -> String {
    if key.servers.is_empty() {
        return String::new();
    }
    let shown = &key.servers[..key.servers.len().min(SERVERS_SHOWN)];
    let more = key.hosts.saturating_sub(shown.len());
    match more {
        0 => shown.join(", "),
        n => format!("{}, +{n} more", shown.join(", ")),
    }
}

/// What is known about whether a key is in the agent.
pub(super) fn agent_words(key: &KeyRow) -> &'static str {
    match (key.in_agent, key.agents_unread) {
        (true, _) => "Your key agent has it.",
        (false, true) => "Key agent: Not known.",
        (false, false) => "Your key agent does not have it.",
    }
}

/// Which servers may be offered the key, and whether it has a passphrase when known.
pub(super) fn used_by(key: &KeyRow) -> String {
    if key.usage_unasked {
        return match key.passphrase {
            Passphrase::Set => "Has a passphrase".to_owned(),
            _ => String::new(),
        };
    }
    let used = match key.hosts {
        0 if key.hosts_unread => "Hosts not checked".to_owned(),
        0 => "No matching server settings".to_owned(),
        1 => "May be offered to 1 server".to_owned(),
        n => format!("May be offered to {n} servers"),
    };
    match key.passphrase {
        Passphrase::Set => format!("{used} \u{b7} has a passphrase"),
        _ => used,
    }
}

#[cfg(test)]
#[path = "connections_keys_tests.rs"]
mod tests;
