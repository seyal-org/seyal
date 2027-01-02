use super::*;

fn read_tag(app: &App, index: usize) -> &Value {
    &app.cx.view.stub.as_ref().unwrap().context_requests[index]
}

fn reply(contexts: &[&str], tag: &Value) -> Value {
    let contexts: Vec<_> = contexts
        .iter()
        .map(|name| json!({"name": name, "cluster": "example.invalid", "current": true}))
        .collect();
    let mut value = json!({"contexts": contexts});
    crate::app::cx::requests::attach(&mut value, tag);
    value
}

fn page_words(app: &App) -> Vec<String> {
    crate::app::cx::kube_page::accessible(app, Page::Kubernetes)
        .into_iter()
        .map(|(_, word, _)| word)
        .collect()
}

#[test]
fn reopened_view_uses_one_current_context_reply_for_the_rail_and_actions() {
    let mut show = manage();
    show.page = Some("kubernetes".into());
    let mut app = app_at(1488, stub(), show.clone());
    let stale = reply(&["earlier-context"], read_tag(&app, 0));
    app.cx_reset_for_test();
    app.cx_show(show);
    let fresh = reply(&["current-context", "other-context"], read_tag(&app, 1));

    app.cx_answered("kube.contexts", &stale);
    assert_eq!(count_of(&app, "Kubernetes"), None);
    let words = page_words(&app);
    assert!(
        words
            .iter()
            .any(|word| word.contains("Reading your kubeconfig"))
    );
    assert!(!words.iter().any(|word| word.contains("earlier-context")));
    assert!(
        !words
            .iter()
            .any(|word| word == crate::app::cx::kube_page::OPEN_SHELL)
    );

    assert!(app.cx_answered("kube.contexts", &fresh));
    assert_eq!(count_of(&app, "Kubernetes"), Some(2));
    let words = page_words(&app);
    assert!(words.iter().any(|word| word.contains("current-context")));
    assert!(
        words
            .iter()
            .any(|word| word == crate::app::cx::kube_page::OPEN_SHELL)
    );
    assert!(!words.iter().any(|word| word.contains("earlier-context")));

    app.cx_answered("kube.contexts", &stale);
    assert_eq!(count_of(&app, "Kubernetes"), Some(2));
    assert_eq!(page_words(&app), words);
}
