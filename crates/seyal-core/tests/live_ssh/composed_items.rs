use super::*;

#[test]
fn live_composed_items_call_through_their_own_host() {
    let _l = need_live!();
    let (r, _d) = rt("compose");
    let h = add(&r, "c", "livebox", json!({}));
    let item = ok(
        &r,
        "compose.attach",
        json!({"host": h, "kind": "session", "target": "s3", "title": "build"}),
    );
    assert!(item["title"].as_str().unwrap().starts_with(&h));
    // The call crosses a real sshd to the remote seyalctl stand-in, which echoes what it got.
    let v = ok(
        &r,
        "compose.call",
        json!({"id": item["id"], "action": "session.read"}),
    );
    assert_eq!(v["execution_host"], h.as_str(), "{v}");
    assert!(v.to_string().contains("session.read"), "{v}");
}
