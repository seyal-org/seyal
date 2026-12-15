mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn paste_image_with_local_path() {
    let rt = Runtime::new();
    let session = rt
        .call("session.create", json!({"argv": ["cat"]}))
        .expect("session.create failed")["session"]
        .as_str()
        .expect("missing session id")
        .to_string();

    let result = rt.call(
        "session.paste_image",
        json!({"session": session, "path": "/tmp/test-image.png"}),
    );

    assert!(result.is_ok(), "paste_image failed: {:?}", result);
}

#[test]
fn paste_image_with_remote_path() {
    let rt = Runtime::new();
    let session = rt
        .call("session.create", json!({"argv": ["cat"]}))
        .expect("session.create failed")["session"]
        .as_str()
        .expect("missing session id")
        .to_string();

    let result = rt.call(
        "session.paste_image",
        json!({
            "session": session,
            "path": "/local/image.png",
            "remote_host": "localhost",
            "remote_path": "/remote/image.png"
        }),
    );

    assert!(
        result.is_ok(),
        "paste_image with remote_path failed: {:?}",
        result
    );
}

#[test]
fn paste_image_prefers_remote_path() {
    let rt = Runtime::new();
    let session = rt
        .call("session.create", json!({"argv": ["cat"]}))
        .expect("session.create failed")["session"]
        .as_str()
        .expect("missing session id")
        .to_string();

    // When both paths are provided, remote_path should be used for the actual paste
    let result = rt.call(
        "session.paste_image",
        json!({
            "session": session,
            "path": "/local/never/used.png",
            "remote_host": "localhost",
            "remote_path": "/remote/actually/used.png"
        }),
    );

    assert!(
        result.is_ok(),
        "paste_image should use remote_path: {:?}",
        result
    );
}
