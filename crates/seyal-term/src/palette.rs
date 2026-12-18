use serde_json::Value;

pub(super) fn action_matches(action: &Value, query: &str) -> bool {
    let text = format!(
        "{} {} {}",
        action["name"].as_str().unwrap_or(""),
        action["description"].as_str().unwrap_or(""),
        action["keywords"].as_str().unwrap_or("")
    )
    .to_lowercase();
    let mut chars = text.chars();
    query
        .to_lowercase()
        .chars()
        .all(|needle| chars.by_ref().any(|ch| ch == needle))
}

fn words(text: &str) -> String {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn action_rank(action: &Value, query: &str, query_words: &str) -> u8 {
    if query.is_empty() {
        return 0;
    }
    let name = action["name"].as_str().unwrap_or("").to_lowercase();
    let description = action["description"].as_str().unwrap_or("").to_lowercase();
    let name_words = words(&name);
    if name == query {
        0
    } else if name.starts_with(query)
        || !query_words.is_empty() && name_words.starts_with(query_words)
    {
        1
    } else if name.contains(query) || !query_words.is_empty() && name_words.contains(query_words) {
        2
    } else if word_boundary_subsequence(&name, query) {
        3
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

pub(super) fn palette_window(len: usize, selected: usize, capacity: usize) -> (usize, usize) {
    let visible = len.min(capacity);
    let first = selected
        .saturating_sub(visible.saturating_sub(1))
        .min(len.saturating_sub(visible));
    (first, visible)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
