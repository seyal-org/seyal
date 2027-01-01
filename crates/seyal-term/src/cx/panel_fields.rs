//! The fields of the host panel as a pure model: what Core saved, what is typed and not saved
//! yet, the rules checked before anything is sent, and the one parameter each edit sends.

use serde_json::{Value, json};

use super::super::panels::plain;

/// Longest text a field holds.
pub(in crate::app) const FIELD_MAX: usize = 512;

pub(in crate::app::cx) fn field_length() -> String {
    format!("This field takes at most {FIELD_MAX} characters. Nothing was added.")
}
/// The most drafts kept; the oldest goes first.
pub(in crate::app) const MAX_DRAFTS: usize = 64;

pub(in crate::app) const ADDRESS_RULE: &str = "Type a host name or address. Not saved.";
pub(in crate::app) const USER_RULE: &str = "A user name has no spaces. Not saved.";
pub(in crate::app) const PORT_RULE: &str = "Port must be 1 to 65535. Not saved.";
/// Core's rule for a tag (`remote/profile.rs`), for the panel and New Host alike.
pub(in crate::app) const TAG_RULE: &str =
    "A tag is 1 to 24 letters, digits or - _ . : /. Not saved.";
const TAG_CHARS: usize = 24;
pub(in crate::app::cx) const TAG_LENGTH: &str = "A tag can have at most 24 characters. Not saved.";
pub(in crate::app) const NOT_SAVED: &str = "Not saved.";

/// One thing about a host that the panel can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum Field {
    Address,
    User,
    Port,
    Through,
    Key,
    Group,
    Environment,
    Tags,
    UploadDir,
    ForwardAgent,
    IdentitiesOnly,
}

impl Field {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Field::Address => "Address",
            Field::User => "User",
            Field::Port => "Port",
            Field::Through => "Connect through",
            Field::Key => "Key",
            Field::Group => "Group",
            Field::Environment => "Environment",
            Field::Tags => "Tags",
            Field::UploadDir => "Upload folder",
            Field::ForwardAgent => "Forward my ssh agent to this host",
            Field::IdentitiesOnly => "Use only this key",
        }
    }

    /// Whether text is typed into it.
    pub(in crate::app) fn typed(self) -> bool {
        matches!(
            self,
            Field::Address
                | Field::User
                | Field::Port
                | Field::Through
                | Field::Tags
                | Field::UploadDir
        )
    }

    /// Whether what is typed is added to a list, not the whole value.
    pub(in crate::app) fn adds(self) -> bool {
        matches!(self, Field::Through | Field::Tags)
    }

    /// Whether a change to it takes effect only for a connection made after it.
    pub(in crate::app) fn of_the_connection(self) -> bool {
        matches!(
            self,
            Field::Address | Field::User | Field::Port | Field::Through | Field::Key
        )
    }
}

/// What `host.list` says is saved for one host, bounded and printable.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Record {
    pub id: String,
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub proxy_jump: Option<String>,
    pub identity_file: Option<String>,
    /// The host's own label; `None` when it takes its group's.
    pub environment: Option<String>,
    pub tags: Vec<String>,
    pub forward_agent: bool,
    pub identities_only: bool,
    pub upload_dir: Option<String>,
    pub ssh_alias: Option<String>,
    /// The OpenSSH config the alias is read from.
    pub source: Option<String>,
}

pub(in crate::app) fn record(row: &Value) -> Option<Record> {
    let text = |key: &str| {
        row[key]
            .as_str()
            .map(crate::app::panels::path)
            .filter(|s| !s.is_empty())
    };
    Some(Record {
        id: crate::app::panels::name(row["host_id"].as_str()?),
        host: crate::app::panels::plain(row["host"].as_str().unwrap_or(""), 255),
        user: text("user"),
        port: row["port"].as_u64().and_then(|p| u16::try_from(p).ok()),
        proxy_jump: text("proxy_jump"),
        identity_file: text("identity_file"),
        environment: text("environment"),
        tags: row["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(crate::app::panels::name)
            .filter(|t| !t.is_empty())
            .take(16)
            .collect(),
        forward_agent: row["forward_agent"] == true,
        identities_only: row["identities_only"] == true,
        upload_dir: text("upload_dir"),
        ssh_alias: text("ssh_alias"),
        source: text("source"),
    })
}

impl Record {
    /// The jump hops in order.
    pub(in crate::app) fn hops(&self) -> Vec<&str> {
        self.proxy_jump
            .as_deref()
            .map(|j| j.split(',').filter(|h| !h.is_empty()).collect())
            .unwrap_or_default()
    }

    /// The saved text of a field that shows one whole value.
    pub(in crate::app) fn saved(&self, field: Field) -> String {
        match field {
            Field::Address => self.host.clone(),
            Field::User => self.user.clone().unwrap_or_default(),
            Field::Port => self.port.map(|p| p.to_string()).unwrap_or_default(),
            Field::UploadDir => self.upload_dir.clone().unwrap_or_default(),
            _ => String::new(),
        }
    }
}

/// Text a person typed and Core has not taken.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Draft {
    pub host: String,
    pub field: Field,
    pub text: String,
    /// The rule under the field, once it was refused.
    pub error: Option<String>,
}

#[derive(Default)]
pub(in crate::app) struct Drafts {
    list: Vec<Draft>,
}

impl Drafts {
    pub(in crate::app) fn get(&self, host: &str, field: Field) -> Option<&Draft> {
        self.list
            .iter()
            .find(|d| d.host == host && d.field == field)
    }

    /// Sets what is typed; a rule shown for the old text goes.
    pub(in crate::app) fn set(&mut self, host: &str, field: Field, text: String) {
        match self
            .list
            .iter_mut()
            .find(|d| d.host == host && d.field == field)
        {
            Some(draft) => {
                draft.text = text;
                draft.error = None;
            }
            None => {
                if self.list.len() >= MAX_DRAFTS {
                    self.list.remove(0);
                }
                self.list.push(Draft {
                    host: host.to_owned(),
                    field,
                    text,
                    error: None,
                });
            }
        }
    }

    pub(in crate::app) fn refuse(&mut self, host: &str, field: Field, why: String) {
        if let Some(draft) = self
            .list
            .iter_mut()
            .find(|d| d.host == host && d.field == field)
        {
            draft.error = Some(why);
        }
    }

    /// The fields of `host` with something unsaved, in the order they were typed.
    pub(in crate::app) fn fields_of(&self, host: &str) -> Vec<Field> {
        let of = self.list.iter().filter(|d| d.host == host);
        of.map(|d| d.field).collect()
    }

    pub(in crate::app) fn drop(&mut self, host: &str, field: Field) -> bool {
        let before = self.list.len();
        self.list.retain(|d| d.host != host || d.field != field);
        before != self.list.len()
    }

    pub(in crate::app) fn of_host(&self, host: &str) -> bool {
        self.list.iter().any(|d| d.host == host)
    }

    /// Forgets the drafts of `hosts`.
    pub(in crate::app) fn drop_hosts(&mut self, hosts: &[String]) {
        self.list.retain(|d| !hosts.contains(&d.host));
    }

    #[cfg(test)]
    pub(in crate::app) fn len(&self) -> usize {
        self.list.len()
    }
}

/// What leaving a field with `text` in it does.
#[derive(Debug, PartialEq)]
pub(in crate::app) enum Check {
    /// Nothing to send: the draft goes.
    Unchanged,
    /// The rule it breaks: nothing is sent.
    Invalid(&'static str),
    /// The `host.edit` parameters besides the host.
    Send(Value),
}

pub(in crate::app) fn check(record: &Record, field: Field, text: &str) -> Check {
    let value = crate::app::form::trim_spaces(text);
    if !field.adds() && value == record.saved(field) {
        return Check::Unchanged;
    }
    let or_null = || {
        if value.is_empty() {
            Value::Null
        } else {
            json!(value)
        }
    };
    let spaced = value.chars().any(char::is_whitespace);
    match field {
        Field::Address if value.is_empty() || spaced => Check::Invalid(ADDRESS_RULE),
        Field::Address => Check::Send(json!({"host": value})),
        Field::User if spaced => Check::Invalid(USER_RULE),
        Field::User => Check::Send(json!({"user": or_null()})),
        Field::Port if value.is_empty() => Check::Send(json!({"port": null})),
        Field::Port => match value.parse::<u16>() {
            Ok(port) if port > 0 && value.bytes().all(|b| b.is_ascii_digit()) => {
                Check::Send(json!({"port": port}))
            }
            _ => Check::Invalid(PORT_RULE),
        },
        Field::UploadDir => Check::Send(json!({"upload_dir": or_null()})),
        Field::Through if value.is_empty() => Check::Unchanged,
        Field::Through => {
            let mut hops = record.hops();
            hops.push(value);
            Check::Send(json!({"proxy_jump": hops.join(",")}))
        }
        Field::Tags if value.is_empty() => Check::Unchanged,
        Field::Tags => {
            let allowed = |c: char| c.is_alphanumeric() || "-_.:/".contains(c);
            if value.chars().count() > TAG_CHARS {
                return Check::Invalid(TAG_LENGTH);
            }
            if !value.chars().all(allowed) {
                return Check::Invalid(TAG_RULE);
            }
            let mut tags = record.tags.clone();
            if tags
                .iter()
                .any(|t| t.to_lowercase() == value.to_lowercase())
            {
                return Check::Unchanged;
            }
            tags.push(value.to_owned());
            Check::Send(json!({"tags": tags}))
        }
        Field::Key | Field::Group | Field::Environment => Check::Unchanged,
        Field::ForwardAgent | Field::IdentitiesOnly => Check::Unchanged,
    }
}

/// What puts a field back as it was saved, for the edit about to replace it.
pub(in crate::app) fn undo_of(record: &Record, field: Field) -> Option<Value> {
    let old = record.saved(field);
    let or_null = || {
        if old.is_empty() {
            Value::Null
        } else {
            json!(old)
        }
    };
    match field {
        Field::Address => Some(json!({"host": old})),
        Field::User => Some(json!({"user": or_null()})),
        Field::Port => Some(json!({"port": record.port})),
        Field::UploadDir => Some(json!({"upload_dir": or_null()})),
        Field::Key => Some(json!({"identity_file": record.identity_file})),
        Field::Through => Some(json!({"proxy_jump": record.proxy_jump})),
        Field::Tags => Some(json!({"tags": record.tags})),
        Field::IdentitiesOnly => Some(json!({"identities_only": record.identities_only})),
        Field::Group | Field::Environment | Field::ForwardAgent => None,
    }
}

/// Core's words for a refusal, as the line under a field.
pub(in crate::app) fn refusal(message: &str) -> String {
    let why = plain(message, 200);
    let stop = if why.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    format!("{why}{stop} {NOT_SAVED}")
}

/// What `ssh -G` makes of a host's alias, from the import dry run.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Effective {
    pub host: String,
    pub user: String,
    pub port: String,
    pub key: Option<String>,
    /// The reply said which key files apply; a short row of a large read does not.
    pub key_read: bool,
    pub through: Option<String>,
    /// `ssh` was asked: else this is only what the alias's own block says.
    pub read: bool,
}

pub(in crate::app) fn effective(reply: &Value, alias: &str) -> Option<Effective> {
    let found = reply["candidates"]
        .as_array()?
        .iter()
        .find(|c| c["alias"] == alias)?;
    let (e, read) = match found.get("written") {
        Some(written) => (written.as_object()?, false),
        None => (found["effective"].as_object()?, true),
    };
    let text = |key: &str| {
        e.get(key)
            .and_then(Value::as_str)
            .map(crate::app::panels::path)
            .filter(|s| !s.is_empty())
    };
    Some(Effective {
        read,
        host: text("hostname").unwrap_or_default(),
        user: text("user").unwrap_or_default(),
        port: e
            .get("port")
            .and_then(Value::as_u64)
            .map(|p| p.to_string())
            .unwrap_or_default(),
        key: e
            .get("identity_files")
            .and_then(Value::as_array)
            .and_then(|all| all.first())
            .and_then(Value::as_str)
            .map(crate::app::panels::path),
        key_read: e.contains_key("identity_files"),
        through: text("proxy_jump").filter(|j| j != "none"),
    })
}

/// A key `sshkey.list` found: its path, and whether an agent holds it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct KeyRow {
    pub path: String,
    /// `Loaded`, `Not loaded`, or `Not checked` when not every agent could be asked.
    pub state: &'static str,
}

/// The most keys a picker offers.
const KEYS_MOST: usize = 64;

/// The keys of an `sshkey.list` reply as a picker offers them, and how many it leaves out.
pub(in crate::app) fn keys(reply: &Value) -> (Vec<KeyRow>, usize) {
    let list = crate::app::connections_keys::parse_list(reply);
    let left = list.omitted + list.keys.len().saturating_sub(KEYS_MOST);
    let rows = list.keys.iter().take(KEYS_MOST).map(|key| KeyRow {
        path: key.file.clone(),
        state: if key.in_agent {
            "Loaded"
        } else if key.agents_unread {
            "Not checked"
        } else {
            "Not loaded"
        },
    });
    (rows.collect(), left)
}

/// The line that says a picker does not list every key.
pub(in crate::app) fn left_out_words(left: usize) -> Option<String> {
    match left {
        0 => None,
        1 => Some("1 more key is not listed.".to_owned()),
        n => Some(format!("{n} more keys are not listed.")),
    }
}

/// The last part of a path.
pub(in crate::app) fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Record {
        record(
            &json!({"host_id": "h1", "host": "10.0.4.21", "user": "ops", "port": 22,
            "proxy_jump": "me@bastion.example", "tags": ["postgres"]}),
        )
        .unwrap()
    }

    #[test]
    fn each_field_has_its_rule_and_sends_only_itself() {
        let record = saved();
        for bad in ["70000", "0", "22a", "+22", "-1"] {
            assert_eq!(
                check(&record, Field::Port, bad),
                Check::Invalid(PORT_RULE),
                "{bad}"
            );
        }
        assert_eq!(
            check(&record, Field::Port, "2222"),
            Check::Send(json!({"port": 2222}))
        );
        assert_eq!(
            check(&record, Field::Port, ""),
            Check::Send(json!({"port": null}))
        );
        assert_eq!(check(&record, Field::Port, "22"), Check::Unchanged);
        assert_eq!(
            check(&record, Field::User, ""),
            Check::Send(json!({"user": null}))
        );
        assert_eq!(
            check(&record, Field::User, "a b"),
            Check::Invalid(USER_RULE)
        );
        assert_eq!(
            check(&record, Field::Address, " "),
            Check::Invalid(ADDRESS_RULE)
        );
        assert_eq!(
            check(&record, Field::Through, "ops@gw.example"),
            Check::Send(json!({"proxy_jump": "me@bastion.example,ops@gw.example"}))
        );
        assert_eq!(
            check(&record, Field::Tags, "eu west"),
            Check::Invalid(TAG_RULE)
        );
        assert_eq!(check(&record, Field::Tags, "Postgres"), Check::Unchanged);
        assert_eq!(
            check(&record, Field::Tags, "eu-west"),
            Check::Send(json!({"tags": ["postgres", "eu-west"]}))
        );
        assert_eq!(
            refusal("invalid proxy_jump"),
            "invalid proxy_jump. Not saved."
        );
    }

    #[test]
    fn drafts_are_bounded_and_the_oldest_goes_first() {
        let mut drafts = Drafts::default();
        for i in 0..MAX_DRAFTS + 3 {
            drafts.set(&format!("h{i}"), Field::Port, "x".into());
        }
        assert_eq!(drafts.len(), MAX_DRAFTS);
        assert!(!drafts.of_host("h0"));
        assert!(drafts.of_host("h3"));
        drafts.refuse("h3", Field::Port, PORT_RULE.into());
        drafts.set("h3", Field::Port, "y".into());
        assert_eq!(drafts.get("h3", Field::Port).unwrap().error, None);
        assert!(drafts.drop("h3", Field::Port));
        assert!(!drafts.drop("h3", Field::Port));
    }
}
