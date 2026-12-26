use super::*;
use serde_json::json;

const NOW: u64 = 1_000_000;

fn list() -> Value {
    json!([
        {"token_id":"t1","label":"deploy bot","hosts":["h1"],"families":["exec","forward"],
         "expires": NOW + 7300, "revoked": false, "active": true, "protected": true},
        {"token_id":"t2","label":"reader","hosts":["h1","h2"],"families":null,
         "expires": NOW + 90, "revoked": false, "active": true, "protected": false},
        {"token_id":"t3","label":"revoked","hosts":["h1"],"revoked":true,"active":false,"expires":NOW+9999},
        {"token_id":"t4","label":"elsewhere","hosts":["h2"],"revoked":false,"active":true,"expires":NOW+9999},
        {"token_id":"t5","label":"no host limit","hosts":null,"revoked":false,"active":true,"expires":NOW+9999}
    ])
}

#[test]
fn rows_are_the_active_grants_naming_the_host_with_what_they_may_do_and_for_how_long() {
    assert_eq!(count_for(&list(), "h1"), 2);
    assert_eq!(count_for(&list(), "h2"), 2);
    assert_eq!(count_for(&list(), "h9"), 0);
    let rows = access_rows(&list(), "h1", "me", NOW);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].1, "deploy bot");
    assert_eq!(
        rows[0].2,
        "Can run any command as me, and use forwards \u{b7} allowed on Protected \u{b7} 2 h left"
    );
    assert!(rows[1].2.ends_with("1 min left"), "{rows:?}");
}

#[test]
fn the_time_left_is_in_words() {
    assert_eq!(left_words(NOW + 30, NOW), "under a minute left");
    assert_eq!(left_words(NOW + 300, NOW), "5 min left");
    assert_eq!(left_words(NOW + 2 * 86_400 + 5, NOW), "2 days left");
    assert_eq!(left_words(NOW, NOW), "expired");
}

#[test]
fn grant_text_is_cleaned() {
    let list = json!([{"token_id":"t1","label":"bad\u{1b}[31m\nname","hosts":["h1"],
        "families":["ex\u{7}ec"],"expires":NOW+60,"revoked":false,"active":true}]);
    let rows = access_rows(&list, "h1", "", NOW);
    assert!(
        !rows[0].1.contains(['\u{1b}', '\n']) && !rows[0].2.contains('\u{7}'),
        "{rows:?}"
    );
}
