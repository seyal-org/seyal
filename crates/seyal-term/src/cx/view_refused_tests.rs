use super::*;

#[test]
fn a_change_refused_for_several_hosts_names_each() {
    let mut refusing = stub();
    refusing.replies.insert(
        "host.edit".into(),
        Err(ErrorBody::new(
            "invalid_params",
            "the group name is too long",
        )),
    );
    let mut app = opened_with(refusing);
    select(&mut app, &["h3", "h4"]);
    click_on(&mut app, &Hit::BarGroup, ModifiersState::empty());
    submit(&mut app, |field| field.text = "Lab".into());
    let said = app.cx.view.error.clone().expect("said");
    for name in ["staging-web", "build-1", "the group name is too long"] {
        assert!(said.contains(name), "{name}: {said}");
    }
    assert_eq!(app.announcement_now(), said);
}
