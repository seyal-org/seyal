//! The words and facts of a host's port forwards (CONN-005), for the Forwards page and tab, the
//! New Forward sentence and the host chip.
//!
//! Everything comes from Core: `forward.rule_list` (the host's saved rules with their state:
//! open, failed with the last error, or closed) and `forward.list` (what is open, including
//! forwards opened without a rule). Both read local records only.

use serde_json::Value;

use super::appearance::ChromeColors;
use super::cx::forward_form;
use super::form::Form;
use super::gpu::{UiRect, UiScene};
use super::kit;
use super::tokens;

/// Where a forward or rule stands, as Core reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum State {
    Open,
    /// The last attempt failed; the reason is in the row's detail.
    Failed,
    #[default]
    Closed,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            State::Open => "Open",
            State::Failed => "Failed",
            State::Closed => "Closed",
        }
    }
}

pub(super) const EDITED: &str = "Edited; turn it off and on to apply";

/// What an open forward really does (`forward.list`), which a rule edited since may not say.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Live {
    listen: String,
    target: String,
    pub exposed: bool,
    /// The saved rule now says something else.
    pub edited: bool,
}

/// One rule, or one forward open without a rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Row {
    pub rule_id: Option<String>,
    pub forward_id: Option<String>,
    /// `local`, `reverse`, `dynamic` or `socket`.
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub state: State,
    /// The local port of a forward that listens here.
    pub listen_port: Option<u16>,
    pub auto_start: bool,
    /// The rule as Core reported it, for Edit.
    pub rule: Value,
    /// The open forward, when there is one; `kind`, `listen_port` and `detail` are then its own.
    pub live: Option<Live>,
}

fn port_of(listen: &str) -> Option<u16> {
    listen.rsplit_once(':')?.1.parse().ok()
}

fn text(v: &Value, key: &str, max: usize) -> String {
    super::panels::plain(v[key].as_str().unwrap_or(""), max)
}

/// A rule's or forward's id, exactly; one longer than any Core makes is none.
fn id_of(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|id| id.len() <= 255)
        .map(str::to_owned)
}

/// The route of a forward in words: `127.0.0.1:8080 → 127.0.0.1:3000`.
fn route(kind: &str, listen: &str, target: &str) -> String {
    match kind {
        "dynamic" => format!("SOCKS proxy on {listen}"),
        "reverse" => format!("{listen} on the host \u{2192} {target} here"),
        "socket" => "Socket forward".to_owned(),
        _ => format!("{listen} \u{2192} {target}"),
    }
}

fn default_title(kind: &str, port: Option<u16>) -> String {
    let port = port.map(|p| p.to_string()).unwrap_or_default();
    match kind {
        "dynamic" => format!("SOCKS {port}"),
        "reverse" => format!("Remote port {port}"),
        "socket" => "Socket".to_owned(),
        _ => format!("Port {port}"),
    }
}

/// The rows of `rules` (`forward.rule_list`) and the forwards in `open` (`forward.list` for the
/// host) that no rule opened, rules first.
pub(super) fn parse_rows(rules: &Value, open: &Value) -> Vec<Row> {
    let mut rows = Vec::new();
    for r in rules.as_array().into_iter().flatten().take(64) {
        // The open forward of this rule: a rule edited since keeps doing what it did.
        let running = open.as_array().into_iter().flatten().find(|f| {
            r["state"] == "open"
                && r["forward_id"].is_string()
                && f["forward_id"] == r["forward_id"]
                && f["state"].as_str().is_none_or(|s| s == "open")
        });
        let live = running.map(|f| live_of(r, f));
        let kind = text(running.unwrap_or(r), "kind", 16);
        let listen = match &live {
            Some(live) => live.listen.clone(),
            None => text(r, "listen", 64),
        };
        let target = match (&live, r["target_host"].as_str(), r["target_port"].as_u64()) {
            (Some(live), ..) => live.target.clone(),
            (None, Some(h), Some(p)) => format!("{}:{p}", super::panels::plain(h, 255)),
            _ => String::new(),
        };
        let port = match &live {
            Some(live) => port_of(&live.listen),
            None => r["listen_port"]
                .as_u64()
                .and_then(|p| u16::try_from(p).ok()),
        };
        let state = match r["state"].as_str() {
            Some("open") => State::Open,
            Some("failed") => State::Failed,
            _ => State::Closed,
        };
        let label = text(r, "label", 64);
        let auto_start = r["auto_start"].as_bool().unwrap_or(false);
        let mut detail = match state {
            State::Failed => format!(
                "Failed \u{b7} {}",
                super::panels::plain(r["last_error"].as_str().unwrap_or("did not open"), 160)
            ),
            _ => format!("{} \u{b7} {}", state.word(), route(&kind, &listen, &target)),
        };
        if auto_start {
            detail.push_str(" \u{b7} opens on connect");
        }
        let exposed = match &live {
            Some(live) => live.exposed,
            None => r["expose"].as_bool().unwrap_or(false),
        };
        if exposed {
            detail.push_str(" \u{b7} all interfaces");
        }
        rows.push(Row {
            // Ids go back to Core as they are; they are never shown.
            rule_id: id_of(&r["rule_id"]),
            forward_id: id_of(&r["forward_id"]),
            title: if label.is_empty() {
                default_title(&kind, port)
            } else {
                label
            },
            kind,
            detail,
            state,
            listen_port: port,
            auto_start,
            rule: r.clone(),
            live,
        });
    }
    for f in open.as_array().into_iter().flatten().take(64) {
        if f["rule_id"].as_str().is_some() || f["state"].as_str().is_some_and(|s| s != "open") {
            continue;
        }
        let kind = text(f, "kind", 16);
        let listen = text(f, "listen", 255);
        let port = (kind != "reverse" && kind != "socket")
            .then(|| port_of(&listen))
            .flatten();
        let by = text(f, "opened_by", 40);
        let mut detail = format!(
            "Open \u{b7} {}",
            route(&kind, &listen, &text(f, "target", 255))
        );
        if !by.is_empty() && by != "person" {
            detail.push_str(" \u{b7} opened by a grant");
        }
        if f["exposed"].as_bool().unwrap_or(false) {
            detail.push_str(" \u{b7} all interfaces");
        }
        rows.push(Row {
            rule_id: None,
            forward_id: id_of(&f["forward_id"]),
            title: default_title(&kind, port),
            kind,
            detail,
            state: State::Open,
            listen_port: port,
            auto_start: false,
            rule: Value::Null,
            live: Some(live_of(&Value::Null, f)),
        });
    }
    rows
}

/// `forward.list`'s row `f` of the saved rule `r` (`null` for a forward no rule opened).
fn live_of(r: &Value, f: &Value) -> Live {
    let exposed = f["exposed"] == true;
    // Compared as Core writes them: the bind address, then the port or target.
    let edited = !r.is_null() && {
        let exposes = r["expose"] == true;
        let bind = if exposes { "0.0.0.0" } else { "127.0.0.1" };
        let port = r["listen_port"].as_u64();
        let target = match r["kind"].as_str() {
            Some("dynamic") => Some("socks".to_owned()),
            _ => r["target_host"]
                .as_str()
                .zip(r["target_port"].as_u64())
                .map(|(host, port)| format!("{host}:{port}")),
        };
        f["kind"] != r["kind"]
            || exposed != exposes
            || port.is_none_or(|p| f["listen"].as_str() != Some(&format!("{bind}:{p}")))
            || f["target"].as_str() != target.as_deref()
    };
    Live {
        listen: text(f, "listen", 255),
        target: text(f, "target", 262),
        exposed,
        edited,
    }
}

/// The count badge the host chip wears while forwards are open: the number in a small capsule
/// at the right end of `rect` (before the chevron). Returns the width it took.
pub(super) fn draw_chip_badge(
    scene: &mut UiScene,
    rect: UiRect,
    count: usize,
    colors: ChromeColors,
) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let text = count.min(99).to_string();
    let w = (kit::text_width(&text, 10.5) + 12.0).max(18.0);
    let h = 16.0_f32.min(rect[3]);
    let x = rect[0] + rect[2] - 26.0 - w;
    let y = rect[1] + (rect[3] - h) * 0.5;
    super::chrome::shape(
        scene,
        [x, y, w, h],
        h * 0.5,
        tokens::tray(colors.dark),
        [0; 4],
    );
    super::chrome::label(
        scene,
        [x + 6.0, y, w - 12.0, h],
        &text,
        10.5,
        colors.sidebar_text,
        true,
    );
    w + 6.0
}

// ---------------------------------------------------------------- the page's words

/// The route of a forward as a sentence, for a host's tab and the Forwards page: an open one as
/// it runs, else the saved rule.
pub(super) fn route_words(row: &Row, host: &str, address: &str) -> String {
    let mut words = sentence(row, host, address);
    // A forward no rule opened that reads as its detail has said so already.
    let exposed = row
        .live
        .as_ref()
        .map_or_else(|| row.rule["expose"] == true, |l| l.exposed);
    if exposed && !words.contains("all interfaces") {
        words.push_str(" \u{b7} all interfaces");
    }
    words
}

fn sentence(row: &Row, host: &str, address: &str) -> String {
    let machine = forward_form::this_machine();
    let inside = forward_form::this_machine_inside();
    let rule = &row.rule;
    let port = |v: &Value| v.as_u64().map(|p| p.to_string()).unwrap_or_default();
    let mut listen = port(&rule["listen_port"]);
    // A forward no rule opened has only what `forward.list` says.
    if rule.is_null() {
        let listen = row
            .listen_port
            .map_or_else(|| row.detail.clone(), |p| p.to_string());
        return match row.kind.as_str() {
            "dynamic" => format!("SOCKS proxy on {inside} {listen}, through {host}"),
            _ => row.detail.clone(),
        };
    }
    let mut target = text(rule, "target_host", 255);
    let mut to = port(&rule["target_port"]);
    if let Some(live) = &row.live {
        listen = row.listen_port.map(|p| p.to_string()).unwrap_or_default();
        if let Some((host, port)) = live.target.rsplit_once(':') {
            (target, to) = (host.to_owned(), port.to_owned());
        }
    }
    let itself = matches!(target.as_str(), "" | "127.0.0.1" | "localhost" | "::1")
        || target == host
        || target == address;
    match row.kind.as_str() {
        "dynamic" => format!("SOCKS proxy on {inside} {listen}, through {host}"),
        "reverse" if itself => format!("{host} {listen} \u{2192} {inside} {to}"),
        "reverse" => {
            format!("{host} {listen} \u{2192} {target} port {to}, by way of {inside}")
        }
        _ if itself => format!("{machine} {listen} \u{2192} {host} {to}"),
        _ => format!("{machine} {listen} \u{2192} {target} port {to}, by way of {host}"),
    }
}

/// Why a rule's port could not be opened here, from Core's words: the port and, when Core names
/// one, the program holding it and its process id.
pub(super) fn port_in_use(row: &Row) -> Option<(u16, Option<(String, u32)>)> {
    let said = row.rule["last_error"].as_str()?;
    let rest = said.strip_prefix("local port ")?;
    let port: u16 = rest.split(' ').next()?.parse().ok()?;
    if !rest.contains("in use") && !rest.contains("is held by") {
        return None;
    }
    let holder = rest
        .split_once(" is already in use by ")
        .and_then(|(_, by)| {
            let (name, pid) = by.rsplit_once(" (pid ")?;
            let pid = pid.strip_suffix(')')?.parse().ok()?;
            Some((super::panels::plain(name, 64), pid))
        });
    Some((port, holder))
}

// ---------------------------------------------------------------- forms

/// The New Forward form of a host (`cx/forward_form.rs`), before the host's name is known.
pub(super) fn add_form(host_id: &str) -> Form {
    super::cx::forward_form::new_form(host_id, "")
}

#[cfg(test)]
#[path = "connections_forwards_tests.rs"]
mod tests;
