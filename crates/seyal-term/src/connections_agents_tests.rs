use super::*;
use serde_json::json;

const NOW: u64 = 1_000_000;

fn list() -> Value {
    let remote = |hosts: &str, can: &[&str]| {
        json!({"hosts": hosts, "kube_contexts": "none", "host_can": can,
            "kube_can": [], "destination_can": [], "destinations": []})
    };
    let all = ["exec", "open_pane", "forward", "copy"];
    json!([
        {"token_id":"t1","label":"deploy bot","hosts":["h1"],
         "remote": remote("listed", &["exec","forward"]),
         "expires": NOW + 7300, "revoked": false, "active": true, "protected": true},
        {"token_id":"t2","label":"reader","hosts":["h1","h2"], "remote": remote("listed", &all),
         "expires": NOW + 90, "revoked": false, "active": true, "protected": false},
        {"token_id":"t3","label":"revoked","hosts":["h1"],"remote": remote("listed", &all),
         "revoked":true,"active":false,"expires":NOW+9999},
        {"token_id":"t4","label":"elsewhere","hosts":["h2"],"remote": remote("listed", &all),
         "revoked":false,"active":true,"expires":NOW+9999},
        {"token_id":"t5","label":"no host limit","hosts":null,"remote": remote("all", &all),
         "revoked":false,"active":true,"expires":NOW+9999}
    ])
}

#[test]
fn rows_are_the_live_grants_reaching_the_host_with_what_they_may_do_and_for_how_long() {
    assert_eq!(count_for(&list(), "h1"), 3);
    assert_eq!(count_for(&list(), "h2"), 3);
    assert_eq!(count_for(&list(), "h9"), 1);
    let rows = host_rows(&list(), "h1", "me", false, NOW);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0].label, "deploy bot");
    assert_eq!(
        rows[0].detail,
        "Can run commands as me, and use forwards \u{b7} allowed on Protected \u{b7} 2 h left"
    );
    assert!(rows[1].detail.ends_with("1 min left"), "{rows:?}");
    assert!(rows[2].detail.contains("every host"), "{rows:?}");
}

#[test]
fn the_time_left_is_in_words() {
    assert_eq!(left_words(NOW + 30, NOW), "under a minute left");
    assert_eq!(left_words(NOW + 300, NOW), "5 min left");
    assert_eq!(left_words(NOW + 2 * 86_400 + 5, NOW), "2 days left");
    assert_eq!(left_words(NOW, NOW), "expired");
}

#[test]
fn grant_text_is_cleaned_for_drawing_and_stopped_by_its_exact_id() {
    let long = "n".repeat(200);
    let list = json!([{"token_id":"T1 ","label":"bad\u{1b}[31m\nname",
        "hosts":["h\u{1b}9"], "kube_contexts":[long], "expires":NOW+60,
        "revoked":false, "active":true}]);
    let groups = page_groups(&list, &[], None, false, NOW);
    assert_eq!(groups.len(), 2);
    for group in &groups {
        for row in &group.rows {
            assert_eq!(row.token_id, "T1 ");
            assert!(!row.label.contains(['\u{1b}', '\n']), "{row:?}");
            assert!(!row.detail.contains('\u{1b}'), "{row:?}");
        }
        assert!(!group.title.contains('\u{1b}'), "{}", group.title);
    }
}

#[test]
fn names_that_differ_only_in_case_are_different_hosts_and_contexts() {
    let list = json!([{"token_id":"t1","label":"a","hosts":["H1"],"kube_contexts":["Dev","dev"],
        "active":true,"remote":{"hosts":"listed","kube_contexts":"listed",
        "host_can":["exec"],"kube_can":["pods"],"destination_can":[],"destinations":[]}}]);
    assert_eq!(count_for(&list, "h1"), 0);
    let web = Saved {
        id: "h1",
        label: "web",
        user: "",
        address: "web.example",
        protected: false,
    };
    let groups = page_groups(&list, &[web], None, false, NOW);
    let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Kubernetes: Dev",
            "Kubernetes: dev",
            "Hosts no longer saved"
        ]
    );
}

#[test]
fn hosts_that_could_not_be_read_are_not_called_gone() {
    let groups = page_groups(&list(), &[], None, true, NOW);
    assert!(
        groups
            .iter()
            .any(|g| g.title == "Hosts that could not be read"),
        "{groups:?}"
    );
    assert!(groups.iter().all(|g| g.title != "Hosts no longer saved"));
}
