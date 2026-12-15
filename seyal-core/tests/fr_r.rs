//! Remote rows that need no ssh: tailnet discovery.
mod common;

use std::os::unix::fs::PermissionsExt;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn tailnet_discovery_lists_candidates_and_reports_a_missing_tool() {
    let r = Runtime::new();
    let d = std::env::temp_dir().join(format!("syts-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    // SAFETY: single test in this process touches the variable.
    unsafe { std::env::set_var("SEYAL_TAILSCALE", d.join("absent")) };
    let v = r.call("host.discover", json!({})).unwrap();
    assert_eq!(
        v["supported"], false,
        "missing capability is not an empty list"
    );
    let script = d.join("tailscale");
    std::fs::write(
        &script,
        r#"#!/bin/sh
[ "$1 $2" = "status --json" ] || exit 2
cat <<'J'
{"Version":"1.80","Self":{"HostName":"me","Online":true},
 "Peer":{"nodekey:aa":{"HostName":"nas","DNSName":"nas.tail1.ts.net.","TailscaleIPs":["100.64.0.2","fd7a::2"],"Online":true,"OS":"linux"},
         "nodekey:bb":{"HostName":"laptop","DNSName":"laptop.tail1.ts.net.","TailscaleIPs":["100.64.0.3"],"Online":false,"OS":"macOS"},
         "nodekey:cc":{"HostName":"-oProxyCommand=evil","Online":true}}}
J
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: same single-test process as above.
    unsafe { std::env::set_var("SEYAL_TAILSCALE", &script) };
    let v = r.call("host.discover", json!({})).unwrap();
    assert_eq!(v["supported"], true);
    let h = v["hosts"].as_array().unwrap();
    assert_eq!(h.len(), 2, "hostile name dropped");
    assert_eq!(
        (h[0]["name"].clone(), h[0]["ssh_ready"].clone()),
        (json!("laptop"), json!(false))
    );
    assert_eq!(
        (h[1]["name"].clone(), h[1]["ssh_ready"].clone()),
        (json!("nas"), json!(true))
    );
    // Discovery adds nothing.
    assert!(
        r.call("host.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        r.call("host.discover", json!({"provider": "x"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
}
