//! Quick Connect's list narrowed to saved hosts: what a scope pill shows at its first level, in
//! the card and in the palette alike, and the host list that goes under the offer of a pill.
//! Pure, as `quick_rows.rs` is.

use super::super::super::hosts::{self, Host, INITIALS, matches_fields};
use super::{
    Data, FAVORITES, Item, OPEN_NOW, RECENT, RECENT_COUNT, Read, Row, SAVED_HOSTS, Target, Tile,
    address_rows, caption, host_row, typed_row,
};

/// Which list narrows to hosts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Only {
    /// The `SSH ›` pill in Quick Connect.
    Card,
    /// The `SSH ›` pill in the command palette.
    Palette,
    /// The hosts under the offer of a pill, matching the lone scope word.
    UnderOffer,
    /// The hosts of the `Forward ›` pill: choosing one goes a level in.
    Forward,
}

/// A command about hosts or keys, in Core's words.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Command {
    pub name: String,
    pub title: String,
    pub description: String,
}

fn row(item: Row) -> Item {
    Item::Row(Box::new(item))
}

fn of_total(shown: usize, total: usize) -> String {
    let word = if total == 1 { "host" } else { "hosts" };
    format!("{shown} of {total} {word}")
}

/// A word that could be a machine's name and nothing more.
fn bare(query: &str) -> bool {
    !query.contains(['@', '.', ':', ' '])
}

pub(super) fn build(
    data: &Data,
    only: Only,
    query: &str,
    read: &Read,
    panes: &[String],
    now: u64,
) -> Vec<Item> {
    let as_host = |host: &Host| {
        let mut row = host_row(host, panes, now);
        if only == Only::Forward {
            row.action = None;
            row.return_mark = true;
            row.buttons.clear();
        }
        row
    };
    let mut out = Vec::new();
    // The offer's word is matched like any other; without one, everything is listed.
    let searching = !query.is_empty();
    if !searching {
        sections(data, &as_host, now, &mut out);
        if data.hosts.is_empty() {
            // Before anything is saved, the config's hosts are what there is.
            let config = super::config_rows(data, "");
            caption(&mut out, super::FROM_CONFIG, config);
        }
        return out;
    }
    let mut found: Vec<(u8, bool, &Host)> = hosts::search(&data.hosts, query)
        .into_iter()
        .map(|(rank, h)| (rank, h.panes.is_empty(), h))
        .collect();
    // Only letters of names matched, and there are commands for the word: they are what it meant.
    let by_letters = found.iter().all(|(rank, ..)| *rank >= INITIALS);
    if by_letters && !data.commands.is_empty() {
        found.clear();
    }
    // The saved host a typed address names is listed even when its words do not match.
    if let Read::Is(address) = read
        && let Some(id) = &address.saved_host_id
        && !found.iter().any(|(.., h)| h.id == *id)
        && let Some(host) = data.hosts.iter().find(|h| h.id == *id)
    {
        found.push((0, host.panes.is_empty(), host));
    }
    found.sort_by_key(|(rank, closed, _)| (*rank, *closed));
    let saved = found.len();
    let mut rows: Vec<Row> = found.iter().map(|(.., h)| as_host(h)).collect();
    rows.extend(
        data.typed
            .iter()
            .filter(|_| only != Only::Forward)
            .filter(|t| matches_fields(&[&t.display], query).is_some())
            .map(|t| typed_row(t, now)),
    );
    if data.hosts.is_empty() {
        rows.extend(super::config_rows(data, query));
    }
    // Beside saved hosts the config's others have their own caption.
    let config = if data.hosts.is_empty() || !matches!(only, Only::Card | Only::Palette) {
        Vec::new()
    } else {
        super::config_rows(data, query)
    };
    let none = rows.is_empty() && config.is_empty();
    // Something matched better than by letters of a saved host's name.
    let firm =
        rows.len() > saved || !config.is_empty() || found.iter().any(|(rank, ..)| *rank < INITIALS);
    if !rows.is_empty() {
        let title = match only {
            Only::Palette => of_total(saved, data.hosts.len()),
            Only::UnderOffer => "Hosts".to_owned(),
            Only::Card | Only::Forward => "SSH hosts".to_owned(),
        };
        caption(&mut out, title, rows);
    }
    if !config.is_empty() {
        out.push(Item::ConfigCaption(data.config_path.clone()));
        out.extend(config.into_iter().map(row));
    }
    if matches!(only, Only::UnderOffer | Only::Forward) {
        if none && only == Only::Forward {
            out.push(Item::Message("No saved host matches.".into()));
        }
        return out;
    }
    let named = matches!(read, Read::Is(a) if a.saved_host_id.is_some());
    if named {
        return out;
    }
    if none && !data.commands.is_empty() {
        out.push(Item::Message(format!(
            "No host called \u{201c}{query}\u{201d}."
        )));
        let commands = data
            .commands
            .iter()
            .map(|c| {
                let mut row = Row::new(
                    Target::Command(c.name.clone()),
                    Tile::Keys,
                    c.title.clone(),
                    c.description.clone(),
                );
                row.return_mark = true;
                row
            })
            .collect();
        caption(&mut out, "SSH commands", commands);
        return out;
    }
    if bare(query) && !matches!(read, Read::Refused(_)) {
        let known = data
            .hosts
            .iter()
            .any(|h| h.label.eq_ignore_ascii_case(query));
        if none {
            out.push(Item::Message("No saved host matches.".into()));
        } else if firm && (only != Only::Card || known) {
            // The palette's list of matches is enough; an exact name is the row itself.
            return out;
        }
        let (title, under) = if none {
            (
                format!("Connect to {query}"),
                "If your SSH config or DNS knows it",
            )
        } else {
            (
                format!("Connect to \u{201c}{query}\u{201d}"),
                "If ssh knows that name",
            )
        };
        let mut connect = Row::new(
            Target::Connect(query.to_owned()),
            Tile::Connect,
            title,
            under.to_owned(),
        );
        connect.return_mark = true;
        out.push(row(connect));
        if none && only == Only::Palette {
            let mut all = Row::new(
                Target::SearchAll,
                Tile::Search,
                format!("Search everything for \u{201c}{query}\u{201d}"),
                "Tabs, panes and commands too".to_owned(),
            );
            all.return_mark = true;
            out.push(row(all));
        }
        return out;
    }
    address_rows(data, query, read, &mut out);
    if out.is_empty() {
        out.push(Item::Message("No saved host matches.".into()));
    }
    out
}

/// Open now, Recent, Favorites, then every other host by name.
fn sections(data: &Data, as_host: &dyn Fn(&Host) -> Row, now: u64, out: &mut Vec<Item>) {
    let mut listed: Vec<&str> = Vec::new();
    let open: Vec<Row> = data
        .hosts
        .iter()
        .filter(|h| !h.panes.is_empty())
        .map(|h| {
            listed.push(&h.id);
            as_host(h)
        })
        .collect();
    caption(out, OPEN_NOW, open);
    let mut recent: Vec<(u64, Option<&str>, Row)> = data
        .hosts
        .iter()
        .filter(|h| h.panes.is_empty())
        .filter_map(|h| Some((h.last_opened_ms?, Some(h.id.as_str()), as_host(h))))
        .collect();
    if data.only != Some(Only::Forward) {
        recent.extend(
            data.typed
                .iter()
                .map(|t| (t.last_ms, None, typed_row(t, now))),
        );
    }
    recent.sort_by_key(|(when, ..)| std::cmp::Reverse(*when));
    recent.truncate(RECENT_COUNT);
    listed.extend(recent.iter().filter_map(|(_, id, _)| *id));
    caption(out, RECENT, recent.into_iter().map(|r| r.2).collect());
    let mut rest: Vec<&Host> = data
        .hosts
        .iter()
        .filter(|h| !listed.contains(&h.id.as_str()))
        .collect();
    rest.sort_by_key(|h| h.label.to_lowercase());
    let favorites = rest.iter().filter(|h| h.favorite).map(|h| as_host(h));
    caption(out, FAVORITES, favorites.collect());
    let others = rest.iter().filter(|h| !h.favorite).map(|h| as_host(h));
    caption(out, SAVED_HOSTS, others.collect());
}
