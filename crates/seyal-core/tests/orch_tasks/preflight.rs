use super::{idle, ok, tab_child};
use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn deterministic_task_target_refusals_do_not_reserve_and_exact_replay_survives_target_exit() {
    let rt = Runtime::new();
    for name in [
        "preflight-lead",
        "preflight-other",
        "preflight-target",
        "preflight-next",
    ] {
        ok(&rt, "agent.start", tab_child(name));
    }
    idle(&rt, "preflight-target");
    idle(&rt, "preflight-next");

    let self_target = rt
        .call(
            "agent.task",
            json!({"from":"preflight-lead","to":"preflight-lead","access":"read","task":"x"}),
        )
        .unwrap_err();
    assert_eq!(
        self_target.code, "invalid_params",
        "{}",
        self_target.message
    );
    let missing_target = rt
        .call(
            "agent.task",
            json!({"from":"preflight-lead","to":"missing-agent","access":"read","task":"x"}),
        )
        .unwrap_err();
    assert_eq!(
        missing_target.code, "not_found",
        "{}",
        missing_target.message
    );
    let missing_thread = rt
        .call(
            "agent.task",
            json!({"from":"preflight-lead","thread":"missing-task","task":"x"}),
        )
        .unwrap_err();
    assert_eq!(
        missing_thread.code, "not_found",
        "{}",
        missing_thread.message
    );

    let first_intent = json!({
        "from":"preflight-other",
        "to":"preflight-target",
        "access":"read",
        "task":"first",
        "request_id":"preflight-replay"
    });
    let first = ok(&rt, "agent.task", first_intent.clone());
    assert_eq!(first["task"], "t1", "refusals did not consume task ids");
    let wrong_owner = rt
        .call(
            "agent.task",
            json!({"from":"preflight-lead","thread":first["task"],"task":"not mine"}),
        )
        .unwrap_err();
    assert_eq!(wrong_owner.code, "denied", "{}", wrong_owner.message);
    let second = ok(
        &rt,
        "agent.task",
        json!({"from":"preflight-lead","to":"preflight-next","access":"read","task":"second"}),
    );
    assert_eq!(second["task"], "t2", "wrong-owner thread did not reserve");

    ok(
        &rt,
        "agent.close",
        json!({"agent":"preflight-target","confirm":true}),
    );
    let replay = ok(&rt, "agent.task", first_intent);
    assert_eq!(replay["task"], first["task"]);
    assert_eq!(replay["replayed"], true);
}
