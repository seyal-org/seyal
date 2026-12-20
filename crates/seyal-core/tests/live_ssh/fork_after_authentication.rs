use super::*;

#[test]
fn live_fork_after_authentication_cannot_detach_panes_or_profile_commands() {
    let _ = need_live!();
    let (r, _d) = rt("fork-after-authentication");
    let host = "forkbox";
    let id = add(&r, "fork profile", host, json!({}));
    let interact = |session: &str, marker: &str| {
        ok(
            &r,
            "session.send_text",
            json!({"session":session,"text":format!("printf '{marker}\\n'\r")}),
        );
        let ready = ok(
            &r,
            "session.wait",
            json!({"session":session,"contains":marker,"timeout_ms":10_000}),
        );
        assert_eq!(ready["matched"], true, "{ready}");
    };
    let command = || {
        let result = ok(
            &r,
            "host.exec",
            json!({"host_id":id,"command":"sleep 1; printf COMMAND_FINISHED"}),
        );
        assert_eq!(result["stdout"], "COMMAND_FINISHED", "{result}");
    };

    // Both pane types are cold: each must stay in the foreground despite ssh_config.
    let freeform = ok(&r, "remote.open_session", json!({"host":host}));
    interact(freeform["session"].as_str().unwrap(), "FREEFORM_READY");
    ok(&r, "session.close", json!({"session":freeform["session"]}));
    let saved = ok(&r, "remote.open_session", json!({"host":host,"host_id":id}));
    interact(saved["session"].as_str().unwrap(), "SAVED_COLD_READY");
    ok(&r, "session.close", json!({"session":saved["session"]}));
    command();

    // Reuse the managed master; check and exit must also ignore ForkAfterAuthentication in config.
    ok(&r, "host.connect", json!({"host_id":id}));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id":id}))["state"],
        "connected"
    );
    let reused = ok(&r, "remote.open_session", json!({"host":host,"host_id":id}));
    interact(reused["session"].as_str().unwrap(), "SAVED_REUSED_READY");
    command();
    ok(&r, "session.close", json!({"session":reused["session"]}));
    ok(&r, "host.disconnect", json!({"host_id":id}));
}
