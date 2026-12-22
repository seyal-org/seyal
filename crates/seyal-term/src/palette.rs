use serde_json::Value;

/// A typed query without what is only decoration: "..." is the ellipsis a title ends in, and
/// trailing punctuation is dropped, so "settings..." means "settings".
pub(super) fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace("...", "\u{2026}")
        .trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, '\u{2026}' | '.' | ',' | ':' | ';' | '!' | '?')
        })
        .to_owned()
}

/// How well a row's title matches the query: 0 the whole title, 1 its start, 2 the start of one
/// of its words, 3 anything else. Rows keep Core's order within a rank, so a destructive command
/// whose title merely contains the word never outranks the plain command named by it.
pub(super) fn title_rank(row: &Value, query: &str) -> u8 {
    let query = normalize(query);
    let title = normalize(row["title"].as_str().unwrap_or(""));
    if query.is_empty() {
        3
    } else if title == query {
        0
    } else if title.starts_with(&query) {
        1
    } else if title
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| !w.is_empty() && w.starts_with(&query))
    {
        2
    } else {
        3
    }
}

pub(super) fn action_matches(action: &Value, query: &str) -> bool {
    let query = normalize(query);
    let query = query.as_str();
    let text = format!(
        "{} {} {}",
        action["name"].as_str().unwrap_or(""),
        action["description"].as_str().unwrap_or(""),
        action["keywords"].as_str().unwrap_or("")
    )
    .to_lowercase();
    let mut chars = text.chars();
    query
        .chars()
        .all(|needle| chars.by_ref().any(|ch| ch == needle))
}

fn words(text: &str) -> String {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The words of a lowercased query, as [`text_rank`] takes them.
pub(super) fn query_words(query: &str) -> String {
    words(query)
}

/// How well one text matches a lowercased query, best first: 0 the whole text, 1 its start (or
/// the start of its words), 2 inside it, 3 the initials and starts of its words in order, 4 its
/// letters in order anywhere; `None` when it does not match at all. The palette ranks command
/// names with it, and the Connections popover ranks hosts with it.
pub(super) fn text_rank(text: &str, query: &str, query_words: &str) -> Option<u8> {
    let text = text.to_lowercase();
    let text_words = words(&text);
    if text == query {
        Some(0)
    } else if text.starts_with(query)
        || !query_words.is_empty() && text_words.starts_with(query_words)
    {
        Some(1)
    } else if text.contains(query) || !query_words.is_empty() && text_words.contains(query_words) {
        Some(2)
    } else if word_boundary_subsequence(&text, query) {
        Some(3)
    } else if subsequence(&text, query) {
        Some(4)
    } else {
        None
    }
}

fn action_rank(action: &Value, query: &str, query_words: &str) -> u8 {
    if query.is_empty() {
        return 0;
    }
    let name = action["name"].as_str().unwrap_or("");
    let description = action["description"].as_str().unwrap_or("").to_lowercase();
    if let Some(rank) = text_rank(name, query, query_words).filter(|rank| *rank <= 3) {
        rank
    } else if description.contains(query) {
        4
    } else if subsequence(&description, query) {
        5
    } else {
        6
    }
}

fn word_boundary_subsequence(text: &str, query: &str) -> bool {
    let query = query.chars().collect::<Vec<_>>();
    let mut matched = 0usize;
    for word in text.split(|ch: char| !ch.is_alphanumeric()) {
        let chars = word.chars();
        if chars.clone().next() != query.get(matched).copied() {
            continue;
        }
        matched += 1;
        for ch in chars.skip(1) {
            if query.get(matched).copied() == Some(ch) {
                matched += 1;
            }
            if matched == query.len() {
                return true;
            }
        }
        if matched == query.len() {
            return true;
        }
    }
    false
}

fn subsequence(text: &str, query: &str) -> bool {
    let mut chars = text.chars();
    query
        .chars()
        .all(|needle| chars.by_ref().any(|ch| ch == needle))
}

pub(super) fn rank_actions(actions: &mut [Value], query: &str) {
    let query_words = words(query);
    actions.sort_by_key(|action| action_rank(action, query, &query_words));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_plain_command_ranks_above_one_that_only_contains_the_word() {
        let mut rows = [
            json!({"title": "Reset Settings\u{2026}"}),
            json!({"title": "Close Tab"}),
            json!({"title": "Settings\u{2026}"}),
        ];
        rows.sort_by_key(|r| title_rank(r, "settings..."));
        assert_eq!(rows[0]["title"], "Settings\u{2026}");
        assert_eq!(rows[1]["title"], "Reset Settings\u{2026}");
        assert!(action_matches(
            &json!({"name": "Settings\u{2026}"}),
            "settings..."
        ));
    }

    #[test]
    fn sidebar_presets_rank_first_without_typing_the_punctuation() {
        let mut actions = vec![
            json!({"name":"agent.start","description":"Open the sidebar for workspaces"}),
            json!({"name":"sidebar.rows","description":"Sidebar rows in workspaces"}),
            json!({"name":"Sidebar: Workspaces Only"}),
            json!({"name":"Sidebar: Workspaces and Tabs"}),
            json!({"name":"Sidebar: Workspaces, Tabs and Panes"}),
        ];
        rank_actions(&mut actions, "sidebar workspaces");
        assert!(actions[..3].iter().all(|action| {
            action["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("Sidebar: Workspaces"))
        }));
    }

    #[test]
    fn pane_name_matches_rank_before_unrelated_descriptions() {
        let mut actions = vec![
            json!({"name":"session.send_text","description":"Send text to a session"}),
            json!({"name":"core.restrict","description":"Narrow connection scopes"}),
            json!({"name":"pane.split","description":"Split a pane"}),
            json!({"name":"pane.new","description":"Open pane"}),
        ];
        rank_actions(&mut actions, "pane");
        assert_eq!(actions[0]["name"], "pane.split");
        assert_eq!(actions[1]["name"], "pane.new");
        assert!(
            actions
                .iter()
                .position(|item| item["name"] == "core.restrict")
                .unwrap()
                > 1
        );
    }
}
