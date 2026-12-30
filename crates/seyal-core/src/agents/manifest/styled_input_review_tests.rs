use super::*;

#[test]
fn adding_or_replacing_a_styled_placeholder_is_reviewed_as_weakening() {
    let after = Manifest::builtin();
    let mut before = after.clone();
    before
        .kinds
        .get_mut("opencode")
        .and_then(|kind| kind.input.as_mut())
        .expect("bundled input profile")
        .styled = None;
    assert!(
        weakened_blocking(&before, &after)
            .iter()
            .any(|kind| kind == "opencode")
    );
    let mut replaced = after.clone();
    replaced
        .kinds
        .get_mut("opencode")
        .and_then(|kind| kind.input.as_mut())
        .and_then(|input| input.styled.as_mut())
        .expect("bundled styled input profile")
        .prefix = "Ask anything".into();
    assert!(
        weakened_blocking(&after, &replaced)
            .iter()
            .any(|kind| kind == "opencode")
    );
}

#[test]
fn adding_or_changing_a_painted_suggestion_requires_review() {
    use super::input::PaintedSuggestion;
    use seyal_protocol::screen::Rgb;

    let catalog = Manifest::builtin();
    let kind = catalog
        .kinds
        .iter()
        .find_map(|(kind, entry)| {
            entry
                .input
                .as_ref()?
                .painted_suggestion
                .as_ref()
                .map(|_| kind)
        })
        .expect("the bundled painted suggestion profile");
    let revised = |hint| {
        let mut manifest = catalog.clone();
        manifest
            .kinds
            .get_mut(kind)
            .and_then(|kind| kind.input.as_mut())
            .unwrap()
            .painted_suggestion = hint;
        manifest
    };
    assert!(weakened_blocking(&revised(None), &catalog).contains(kind));
    let changed_color = revised(Some(PaintedSuggestion {
        border: '─',
        plain_foreground: Some(Rgb(60, 60, 60)),
    }));
    assert!(weakened_blocking(&catalog, &changed_color).contains(kind));
    assert!(!weakened_blocking(&catalog, &revised(None)).contains(kind));
}
