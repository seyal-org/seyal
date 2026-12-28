//! The saved host as every Connections surface shows it: what `host.list` says, joined with the
//! panes `panel.state` says run on it, and the words a row, a list and a screen reader use for it.
//! Pure: nothing here asks Core for anything.

use serde_json::Value;

use super::panels::PaneRow;
use super::quick::Route;
use crate::app::connections::Link;
use crate::app::environment_tag::{self, EnvTag};
use crate::app::palette;

// ---------------------------------------------------------------- `host.list`

/// One saved host as `host.list` reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct HostEntry {
    pub id: String,
    pub label: String,
    /// The ssh destination, `user@host` (what `remote.session` takes and a pane row names).
    pub destination: String,
    pub link: Link,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// When a pane was last opened from the profile (Unix ms).
    pub last_opened: Option<u64>,
    /// Forwards open on the host now, and its saved forward rules (CONN-005).
    pub forwards_open: usize,
    pub forward_rules: usize,
    /// The route as the `host.list` row saved it, field by field.
    pub saved: Value,
}

/// The fields of a `host.list` row that say which way it goes, as written.
fn saved_route(row: &Value) -> Value {
    let keys = [
        "host",
        "user",
        "port",
        "identity_file",
        "proxy_jump",
        "ssh_alias",
        "source",
    ];
    Value::Object(
        keys.iter()
            .map(|key| ((*key).to_owned(), row[*key].clone()))
            .collect(),
    )
}

fn parse_entry(host: &Value) -> Option<HostEntry> {
    // Opened by its id, which must be as written; the rest is shown cleaned, and a name or
    // address cleaning changed is never matched or copied into another host (`Host::renamed`).
    let id = crate::app::panels::name(host["host_id"].as_str()?);
    let name = crate::app::panels::plain(host["host"].as_str()?, 255);
    let destination = match host["user"].as_str().filter(|u| !u.is_empty()) {
        Some(user) => format!("{}@{name}", crate::app::panels::plain(user, 255)),
        None => name.clone(),
    };
    let label = crate::app::panels::plain(host["label"].as_str().unwrap_or(""), 255);
    let link = match host["state"].as_str() {
        Some("connected") => Link::Connected,
        Some("failed" | "auth_failed") => match host["error"]["code"].as_str() {
            Some("host_key") => Link::KeyRejected,
            Some("connection_dropped") => Link::Lost,
            _ => Link::Failed,
        },
        _ => Link::Saved,
    };
    let text = |key: &str| {
        host[key]
            .as_str()
            .map(|s| crate::app::panels::plain(s, 255))
            .filter(|s| !s.is_empty())
    };
    Some(HostEntry {
        label: if label.is_empty() { name } else { label },
        id,
        destination,
        link,
        group: text("group"),
        tags: host["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|s| crate::app::panels::plain(s, 255))
            .filter(|t| !t.is_empty())
            .take(8)
            .collect(),
        favorite: host["favorite"].as_bool().unwrap_or(false),
        last_opened: host["last_opened_ms"].as_u64(),
        forwards_open: host["forwards_open"].as_u64().unwrap_or(0).min(999) as usize,
        forward_rules: host["forward_rules"].as_u64().unwrap_or(0).min(999) as usize,
        saved: saved_route(host),
    })
}

pub(in crate::app) fn parse_hosts(list: &Value) -> Vec<HostEntry> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_entry)
        .collect()
}

// ---------------------------------------------------------------- panes on a host

/// The one saved route, of `saved` (id and route), that the `ssh` typed in the pane of `row`
/// goes. `None` for a pane a profile opened, a command that said more than a saved host keeps,
/// and two hosts that go the same way. What a pane is called never counts.
pub(in crate::app) fn typed_host<'a>(
    row: &PaneRow,
    saved: impl Iterator<Item = (&'a str, &'a Value)>,
) -> Option<&'a str> {
    let typed = row
        .typed_ssh
        .as_ref()
        .filter(|_| row.saved_host.is_none())?;
    if !typed.routed || typed.altered || typed.other_options || !typed.replay {
        return None;
    }
    let route = Route {
        user: typed.user.as_deref(),
        host: &typed.destination,
        port: typed.port,
        jump: typed.jump.as_deref(),
        identity_file: typed.identity_file.as_deref(),
        config_file: typed.config_file.as_deref(),
        hostname: typed.hostname.as_deref(),
    };
    let mut same = saved.filter(|(_, saved)| route.is_saved_as(saved));
    let one = same.next()?;
    same.next().is_none().then_some(one.0)
}

/// Whether the pane of `row` runs on the saved host `id`: opened from it, or its own typed
/// route is the one `by_route` found ([`typed_host`]).
pub(in crate::app) fn runs_on(row: &PaneRow, id: &str, by_route: Option<&str>) -> bool {
    let opened = row.saved_host.as_ref().is_some_and(|saved| saved.id == id);
    (opened && row.host.is_some()) || by_route == Some(id)
}

// ---------------------------------------------------------------- the shared model

/// A pane that runs on a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct PaneRef {
    pub pane: String,
    pub tab: String,
    pub workspace: String,
}

/// How a saved host's ssh last ended (`host.list` `last_end`). `reason` is LIKELY, not known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Ended {
    pub reason: String,
    pub at_ms: u64,
    /// The pane it ran in, which may be closed since.
    pub pane: String,
}

/// A saved host as Quick Connect and the Connections view show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Host {
    pub id: String,
    pub label: String,
    /// `[user@]host[:port]`.
    pub address: String,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub last_opened_ms: Option<u64>,
    pub env: Option<EnvTag>,
    pub panes: Vec<PaneRef>,
    pub forwards_open: usize,
    pub state: Link,
    pub last_end: Option<Ended>,
    /// Imported from an OpenSSH config, which keeps applying.
    pub follows_config: bool,
    /// The label shown is not the label saved: no typed text is this host's name.
    pub renamed: bool,
    /// The same for its host or user: no typed text is its address, and it is no jump choice.
    pub readdressed: bool,
    /// The parts of the address.
    pub host: String,
    pub user: Option<String>,
    /// The port saved; none saved is not the same as 22.
    pub port: Option<u16>,
    /// The route as saved, for [`typed_host`].
    saved: Value,
}

fn parse_one(row: &Value) -> Option<Host> {
    let entry = parse_entry(row)?;
    let saved = row["port"].as_u64().filter(|p| *p != 0);
    let port = saved.filter(|p| *p != 22);
    let address = match port {
        // Where a port follows, an IPv6 address is set apart from it.
        Some(port) => {
            let (user, name) = entry
                .destination
                .rsplit_once('@')
                .map_or(("", entry.destination.as_str()), |(u, h)| (u, h));
            let at = if user.is_empty() { "" } else { "@" };
            format!("{user}{at}{}:{port}", bracketed(name))
        }
        None => entry.destination.clone(),
    };
    let end = &row["last_end"];
    let last_end = end["reason"].as_str().map(|reason| Ended {
        reason: crate::app::panels::plain(reason, 64),
        at_ms: end["at_ms"].as_u64().unwrap_or(0),
        pane: crate::app::panels::name(end["pane"].as_str().unwrap_or("")),
    });
    Some(Host {
        address,
        host: crate::app::panels::plain(row["host"].as_str().unwrap_or(""), 255),
        user: row["user"]
            .as_str()
            .map(|user| crate::app::panels::plain(user, 255))
            .filter(|user| !user.is_empty()),
        port: saved.and_then(|p| u16::try_from(p).ok()),
        env: environment_tag::parse(&row["environment_label"]),
        last_end,
        follows_config: row["ssh_alias"].is_string(),
        renamed: !crate::app::panels::intact(row, &["label"]),
        readdressed: !crate::app::panels::intact(row, &["host", "user"]),
        saved: entry.saved,
        id: entry.id,
        label: entry.label,
        group: entry.group,
        tags: entry.tags,
        favorite: entry.favorite,
        last_opened_ms: entry.last_opened,
        forwards_open: entry.forwards_open,
        state: entry.link,
        panes: Vec::new(),
    })
}

impl Host {
    /// The alias of an OpenSSH config it was imported from.
    pub(in crate::app) fn alias(&self) -> Option<&str> {
        self.saved["ssh_alias"].as_str()
    }

    /// Everything that says which way this host goes and what protects it, but not its name.
    pub(in crate::app) fn way(&self) -> impl PartialEq + '_ {
        let protection = self.env.as_ref();
        (&self.host, &self.user, self.port, &self.saved, protection)
    }
}

/// A `host.list` reply, without panes.
pub(in crate::app) fn hosts_from(list: &Value) -> Vec<Host> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_one)
        .collect()
}

/// Fills each host's panes from `panel.state`'s rows. A pane whose ssh has ended is not one that
/// runs there.
pub(in crate::app) fn attach_panes(hosts: &mut [Host], rows: &[PaneRow]) {
    let by_route: Vec<Option<String>> = rows
        .iter()
        .map(|row| {
            let saved = hosts.iter().map(|h| (h.id.as_str(), &h.saved));
            typed_host(row, saved).map(str::to_owned)
        })
        .collect();
    for host in hosts.iter_mut() {
        host.panes = rows
            .iter()
            .zip(&by_route)
            // A pane whose ssh has exited, with any status, is not open.
            .filter(|(row, by)| {
                !row.exited && row.ended.is_none() && runs_on(row, &host.id, by.as_deref())
            })
            .map(|(row, _)| PaneRef {
                pane: row.pane.clone(),
                tab: row.tab.clone(),
                workspace: row.workspace.clone(),
            })
            .collect();
    }
}

// ---------------------------------------------------------------- words

fn counted(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// What a host is doing: `2 panes, 1 forward`. `None` when idle.
pub(in crate::app) fn effect_words(host: &Host) -> Option<String> {
    let parts: Vec<String> = [(host.panes.len(), "pane"), (host.forwards_open, "forward")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, one)| counted(n, one))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The likely reason, in the words every surface uses.
fn reason_words(reason: &str) -> &'static str {
    match reason {
        "no_answer" => "Likely no answer",
        "refused" => "Likely refused",
        "name_not_found" => "Likely a wrong address",
        "sign_in_refused" => "Likely sign-in refused",
        "host_key_changed" => "Likely a changed host key",
        "dropped" => "Likely a lost connection",
        _ => "ssh ended with an error",
    }
}

const SIGNING_IN: &str = "Signing in for its forwards\u{2026}";

/// What is wrong with a host, or being done about it: a full line for a row.
pub(in crate::app) fn trouble_words(host: &Host, now: u64) -> Option<String> {
    if host.state == Link::Connecting {
        return Some(SIGNING_IN.to_owned());
    }
    let end = host.last_end.as_ref()?;
    Some(format!(
        "ssh ended {}. {}.",
        ago(end.at_ms, now),
        reason_words(&end.reason)
    ))
}

/// The trouble without when it happened, for a list.
pub(in crate::app) fn trouble_short(host: &Host) -> Option<String> {
    if host.state == Link::Connecting {
        return Some(SIGNING_IN.to_owned());
    }
    Some(reason_words(&host.last_end.as_ref()?.reason).to_owned())
}

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// How long ago `ms` was, both Unix milliseconds. Days are counted, not named: Term has no way
/// to know the local calendar, and "yesterday" from another time zone is wrong near midnight.
pub(in crate::app) fn ago(ms: u64, now: u64) -> String {
    let passed = now.saturating_sub(ms) / 1000;
    let many = |n: u64, one: &str| format!("{} ago", counted(n as usize, one));
    match passed {
        p if p < MINUTE => "just now".to_owned(),
        p if p < HOUR => many(p / MINUTE, "minute"),
        p if p < DAY => many(p / HOUR, "hour"),
        p => many(p / DAY, "day"),
    }
}

/// Whether `word` is at the start of `field`, or of a word inside it.
fn starts_word(field: &str, word: &str) -> bool {
    field.match_indices(word).any(|(at, _)| {
        !field[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
    })
}

/// Whether a remembered entry can be run again as it was typed. Without Core's word for it, one
/// that used other options cannot.
pub(in crate::app) fn replayable(entry: &serde_json::Value) -> bool {
    entry["replay"]
        .as_bool()
        .unwrap_or(entry["other_options"] != true && entry["other"] != true)
}

/// Why such an entry only fills the field.
pub(in crate::app) const LOSSY: &str = "Used other ssh options";

/// Whether the typed `text` asks for another user than `user`: ssh takes a user exactly as it
/// is written, so such a host is never what was typed, whatever it is called.
pub(in crate::app) fn another_user(text: &str, user: Option<&str>) -> bool {
    text.rsplit_once('@')
        .is_some_and(|(typed, _)| user != Some(typed))
}

/// The same host: a DNS name or a number in any case, a bare word only as written, since ssh
/// reads it as an alias.
pub(in crate::app) fn same_host(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('.');
    let b = b.trim_end_matches('.');
    a == b || a.contains(['.', ':']) && a.eq_ignore_ascii_case(b)
}

/// `[user@]host[:port]` against the same: the user and the port exactly, the host as
/// [`same_host`].
pub(in crate::app) fn same_address(typed: &str, address: &str) -> bool {
    // A shown address brackets an IPv6 host before its port; it may be typed without.
    compare(typed, address, same_host)
        || address.contains('[') && compare(typed, &address.replace(['[', ']'], ""), same_host)
}

/// `host` with brackets around it when it is an IPv6 address written bare.
pub(in crate::app) fn bracketed(host: &str) -> std::borrow::Cow<'_, str> {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]").into()
    } else {
        host.into()
    }
}

fn compare(a: &str, b: &str, host: fn(&str, &str) -> bool) -> bool {
    let parts = |text: &str| {
        let (user, rest) = match text.rsplit_once('@') {
            Some((user, rest)) => (Some(user.to_owned()), rest),
            None => (None, text),
        };
        // `[v6]:22` or `name:22`; more than one colon bare is an IPv6 address.
        let bracket = rest.strip_prefix('[').and_then(|r| r.split_once(']'));
        let (name, port) = match bracket {
            Some((name, after)) => (name, after.strip_prefix(':').map(str::to_owned)),
            None => match rest.split_once(':') {
                Some((name, port)) if !port.contains(':') => (name, Some(port.to_owned())),
                _ => (rest, None),
            },
        };
        (user, port, name.to_owned())
    };
    let (a, b) = (parts(a), parts(b));
    (a.0, a.1) == (b.0, b.1) && host(&a.2, &b.2)
}

/// Whether every word of `query` is in one of `fields`: 0 when each starts one (or starts a word
/// of one), else 1.
pub(in crate::app) fn matches_fields(fields: &[&str], query: &str) -> Option<u8> {
    let fields: Vec<String> = fields.iter().map(|f| crate::app::form::fold(f)).collect();
    let mut rank = 0;
    for word in palette::normalize(crate::app::form::trim_spaces(query))
        .split(' ')
        .filter(|word| !word.is_empty())
    {
        let starts = fields.iter().any(|field| starts_word(field, word));
        if !starts {
            if !fields.iter().any(|f| f.contains(word)) {
                return None;
            }
            rank = 1;
        }
    }
    Some(rank)
}

/// From this rank of [`matches`] on, only letters of the name matched: its initials and the
/// starts of its words, then its letters in order anywhere.
pub(in crate::app) const INITIALS: u8 = 5;
pub(in crate::app) const SCATTERED: u8 = 6;

/// How well a host matches what was typed (lower is better): 0 the name starts with it, 1 a
/// word is a whole group, tag or environment label, 2 it starts a word inside the name, 3 it
/// starts one in the address, a group, a tag or the label, 4 it is inside one of these, then
/// [`INITIALS`] and [`SCATTERED`]. Every word of the query must match somewhere; the rank is
/// the worst word's.
pub(in crate::app) fn matches(host: &Host, query: &str) -> Option<u8> {
    let query = palette::normalize(crate::app::form::trim_spaces(query));
    let name = crate::app::form::fold(&host.label);
    if name.starts_with(&query) {
        return Some(0);
    }
    let mut whole: Vec<String> = Vec::new();
    whole.extend(host.group.as_deref().map(crate::app::form::fold));
    whole.extend(host.tags.iter().map(|tag| crate::app::form::fold(tag)));
    if let Some(env) = &host.env {
        whole.extend([
            crate::app::form::fold(&env.name),
            crate::app::form::fold(&env.display),
        ]);
    }
    let mut others = whole.clone();
    others.push(crate::app::form::fold(&host.address));
    let mut rank = 0;
    // Only a plain space parts words: any other space belongs to the word it is in.
    for word in query.split(' ').filter(|word| !word.is_empty()) {
        let tier = if name.starts_with(word) {
            0
        } else if whole.iter().any(|field| field == word) {
            1
        } else if starts_word(&name, word) {
            2
        } else if others.iter().any(|field| starts_word(field, word)) {
            3
        } else if name.contains(word) || others.iter().any(|field| field.contains(word)) {
            4
        } else {
            match palette::text_rank(&name, word, word)? {
                3 => INITIALS,
                _ => SCATTERED,
            }
        };
        rank = rank.max(tier);
    }
    Some(rank)
}

/// The hosts that match `query`, in the order given, each with its rank. Hosts that match only
/// by letters of their name are left out as soon as any host matches better.
pub(in crate::app) fn search<'a>(
    hosts: impl IntoIterator<Item = &'a Host>,
    query: &str,
) -> Vec<(u8, &'a Host)> {
    let mut found: Vec<(u8, &Host)> = hosts
        .into_iter()
        .filter_map(|host| Some((matches(host, query)?, host)))
        .collect();
    if found.iter().any(|(rank, _)| *rank < INITIALS) {
        found.retain(|(rank, _)| *rank < INITIALS);
    }
    found
}

/// A host's row as a screen reader says it: name, group, environment, "protected", what it is
/// doing, what is wrong, "favorite".
pub(in crate::app) fn spoken(host: &Host) -> String {
    let mut parts = vec![host.label.clone()];
    parts.extend(host.group.clone());
    if let Some(env) = &host.env {
        parts.push(env.display.clone());
        if env.protected {
            parts.push("protected".to_owned());
        }
    }
    if !host.panes.is_empty() {
        parts.push(format!("{} open", counted(host.panes.len(), "pane")));
    }
    if host.forwards_open > 0 {
        parts.push(counted(host.forwards_open, "forward"));
    }
    // A host that is in use again is no longer in trouble.
    if (host.panes.is_empty() || host.state == Link::Connecting)
        && let Some(trouble) = trouble_short(host)
    {
        let trouble = trouble.trim_end_matches('\u{2026}');
        let mut chars = trouble.chars();
        parts.extend(
            chars
                .next()
                .map(|c| c.to_lowercase().chain(chars).collect()),
        );
    }
    if host.favorite {
        parts.push("favorite".to_owned());
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn host(extra: Value) -> Host {
        let mut row = json!({"host_id": "h1", "label": "orders-db", "host": "10.0.4.21",
            "user": "ops"});
        for (key, value) in extra.as_object().into_iter().flatten() {
            row[key] = value.clone();
        }
        hosts_from(&json!([row])).remove(0)
    }

    fn pane() -> PaneRef {
        PaneRef {
            pane: "p".into(),
            tab: "t".into(),
            workspace: "w".into(),
        }
    }

    #[test]
    fn effect_words_say_panes_and_forwards_or_nothing() {
        let mut host = host(json!({}));
        assert_eq!(effect_words(&host), None);
        host.panes = vec![pane()];
        assert_eq!(effect_words(&host).as_deref(), Some("1 pane"));
        host.panes.push(pane());
        assert_eq!(effect_words(&host).as_deref(), Some("2 panes"));
        host.forwards_open = 1;
        assert_eq!(effect_words(&host).as_deref(), Some("2 panes, 1 forward"));
        host.panes.clear();
        assert_eq!(effect_words(&host).as_deref(), Some("1 forward"));
    }

    #[test]
    fn trouble_words_for_each_reason() {
        let now = 1_000_000_000;
        assert_eq!(trouble_words(&host(json!({})), now), None);
        for (reason, words) in [
            ("no_answer", "Likely no answer"),
            ("refused", "Likely refused"),
            ("name_not_found", "Likely a wrong address"),
            ("sign_in_refused", "Likely sign-in refused"),
            ("host_key_changed", "Likely a changed host key"),
            ("dropped", "Likely a lost connection"),
            ("unknown", "ssh ended with an error"),
        ] {
            let end = json!({"at_ms": now - 120_000, "reason": reason, "pane": "p"});
            let ended = host(json!({"last_end": end}));
            assert_eq!(
                trouble_words(&ended, now),
                Some(format!("ssh ended 2 minutes ago. {words}."))
            );
            assert_eq!(trouble_short(&ended).as_deref(), Some(words));
        }
        let mut connecting = host(json!({}));
        connecting.state = Link::Connecting;
        assert_eq!(
            trouble_words(&connecting, now).as_deref(),
            Some("Signing in for its forwards\u{2026}")
        );
    }

    #[test]
    fn ago_words() {
        let now = 1_798_286_400_000;
        let back = |seconds: u64| ago(now - seconds * 1000, now);
        assert_eq!(back(5), "just now");
        assert_eq!(back(60), "1 minute ago");
        assert_eq!(back(120), "2 minutes ago");
        assert_eq!(back(3_600), "1 hour ago");
        assert_eq!(back(3 * 3_600), "3 hours ago");
        assert_eq!(back(25 * 3_600), "1 day ago");
        assert_eq!(back(4 * 86_400), "4 days ago");
        assert_eq!(back(14 * 86_400), "14 days ago");
        assert_eq!(ago(now + 5_000, now), "just now");
    }

    #[test]
    fn a_query_matches_name_address_group_tag_and_label() {
        let host = host(
            json!({"group": "Production", "tags": ["payments"], "port": 2222,
            "environment_label": {"name": "prod", "display": "live", "protected": true}}),
        );
        assert_eq!(host.address, "ops@10.0.4.21:2222");
        for (query, rank) in [
            ("orders", 0),
            ("live", 1),
            ("prod", 1),
            ("db", 2),
            ("10.0.4", 3),
            ("ops@", 3),
            ("produc", 3),
            ("pay", 3),
            ("db pay", 3),
            ("rder", 4),
            ("osd", INITIALS),
            ("oeb", SCATTERED),
        ] {
            assert_eq!(matches(&host, query), Some(rank), "{query}");
        }
        assert_eq!(matches(&host, "orders lab"), None, "every word must match");
    }

    #[test]
    fn letters_of_a_name_count_only_when_nothing_matches_better() {
        let two = [
            host(json!({"label": "gpu-box-19"})),
            host(json!({"label": "gpu9"})),
        ];
        let names = |query: &str| -> Vec<String> {
            search(&two, query)
                .iter()
                .map(|(_, h)| h.label.clone())
                .collect()
        };
        assert_eq!(names("gpu9"), ["gpu9"]);
        assert_eq!(names("gb1"), ["gpu-box-19"]);
    }

    #[test]
    fn spoken_rows_match_the_board() {
        let mut db = host(
            json!({"group": "Production", "favorite": true, "forwards_open": 1,
            "environment_label": {"name": "prod", "display": "prod", "protected": true}}),
        );
        db.panes = vec![pane(), pane()];
        assert_eq!(
            spoken(&db),
            "orders-db, Production, prod, protected, 2 panes open, 1 forward, favorite"
        );
        let gpu = host(json!({"label": "gpu-box", "group": "Lab",
            "environment_label": {"name": "dev", "display": "dev", "protected": false},
            "last_end": {"at_ms": 1, "reason": "no_answer", "pane": "p"}}));
        assert_eq!(spoken(&gpu), "gpu-box, Lab, dev, likely no answer");
    }
}
