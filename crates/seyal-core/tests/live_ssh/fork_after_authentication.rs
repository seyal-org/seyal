use super::*;

#[test]
fn live_fork_after_authentication_cannot_detach_panes_or_profile_commands() {
    let live = need_live!();
    if !live.fork_after_authentication {
        common::skipped(
            "ssh client does not support ForkAfterAuthentication; this live behavior verified nothing",
        );
        return;
    }
    let (r, _d) = rt("fork-after-authentication");
    let host = "forkbox";
    let id = add(&r, "fork profile", host, json!({}));
    let interact = |session: &str, marker: &str| {
        let name = marker.strip_suffix("_READY").unwrap();
        ok(
            &r,
            "session.send_text",
            json!({"session":session,"text":format!("printf '%s%s\\n' '{name}' '_READY'\r")}),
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

#[test]
fn live_proxy_jump_helpers_do_not_leave_a_persistent_master() {
    let live = need_live!();
    let (r, _) = rt("proxy-jump-lifecycle");
    let profile = add(
        &r,
        "jump profile",
        "forkbox",
        json!({"port":22,"proxy_jump":"jumpbox,jumpbox-internal"}),
    );
    let pane = ok(
        &r,
        "remote.open_session",
        json!({"host":"forkbox","host_id":profile}),
    );
    ok(
        &r,
        "session.send_text",
        json!({"session":pane["session"],"text":"printf '%s%s\\n' 'JUMP' '_PANE_READY'\r"}),
    );
    let ready = ok(
        &r,
        "session.wait",
        json!({"session":pane["session"],"contains":"JUMP_PANE_READY","timeout_ms":10_000}),
    );
    assert_eq!(ready["matched"], true, "{ready}");
    ok(&r, "session.close", json!({"session":pane["session"]}));
    let output = ok(
        &r,
        "host.exec",
        json!({"host_id":profile,"command":"printf JUMP_FINISHED"}),
    );
    assert_eq!(output["stdout"], "JUMP_FINISHED", "{output}");
    assert!(
        !std::fs::read_dir(&live.dir)
            .unwrap()
            .flatten()
            .any(
                |entry| entry.file_name().to_string_lossy().starts_with("jump-")
                    && entry.path().exists()
            )
    );
}
