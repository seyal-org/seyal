//! Packs: ownership of every action, switching, the refusal and the Browser reference pack.

#[test]
fn every_action_has_exactly_one_owner_and_no_rule_is_stale() {
    let names: Vec<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .map(|a| a.name)
        .collect();
    let problems = seyal_core::packs::problems(names.iter().copied());
    assert!(
        problems.is_empty(),
        "unowned or stale:\n{}",
        problems.join("\n")
    );
}

#[test]
fn the_split_follows_the_design() {
    use seyal_core::packs::{Owner, owner_of};
    assert_eq!(owner_of("session.create"), Some(Owner::Core));
    assert_eq!(owner_of("agent.start"), Some(Owner::Core));
    assert_eq!(owner_of("agent.mail_send"), Some(Owner::Pack("teamwork")));
    assert_eq!(owner_of("secret.set"), Some(Owner::Core));
    assert_eq!(owner_of("secret.job"), Some(Owner::Pack("automation")));
    assert_eq!(owner_of("browser.open"), Some(Owner::Pack("browser")));
    assert_eq!(owner_of("plugin.demo.hello"), Some(Owner::Pack("plugins")));
    assert_eq!(owner_of("inbox.list"), Some(Owner::Core));
    assert_eq!(owner_of("embedder.thing"), None);
}
