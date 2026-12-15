use serde_json::Value;

pub(super) fn action_matches(action: &Value, query: &str) -> bool {
    let text = format!(
        "{} {}",
        action["name"].as_str().unwrap_or(""),
        action["description"].as_str().unwrap_or("")
    )
    .to_lowercase();
    let mut chars = text.chars();
    query
        .to_lowercase()
        .chars()
        .all(|needle| chars.by_ref().any(|ch| ch == needle))
}

fn action_rank(action: &Value, query: &str) -> u8 {
    if query.is_empty() {
        return 0;
    }
    let name = action["name"].as_str().unwrap_or("").to_lowercase();
    let description = action["description"].as_str().unwrap_or("").to_lowercase();
    if name == query {
        0
    } else if name.starts_with(query) {
        1
    } else if name.contains(query) {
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
    actions.sort_by_key(|action| action_rank(action, query));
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
