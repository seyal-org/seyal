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
