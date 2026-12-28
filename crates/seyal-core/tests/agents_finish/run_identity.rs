use super::*;

#[test]
fn checkpoint_rejects_malformed_run_identity_before_path_access() {
    let r = rt();
    assert_eq!(
        code(
            &r,
            "checkpoint.create",
            json!({"path":"/path/that/must/not/be/read", "label":"x", "run_id": 7}),
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "checkpoint.create",
            json!({"path":"/path/that/must/not/be/read", "label":"x", "run_id": null}),
        ),
        "invalid_params"
    );
}
