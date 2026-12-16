use super::*;

#[test]
fn workspace_color_patches_defaults_and_survives_restart() {
    let dir = tmp("workspace-color");
    let state = dir.join("layout.json");
    let workspace;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        let make_workspace =
            |name| rt.call("workspace.create", json!({"name": name})).unwrap()["workspace"].clone();
        workspace = make_workspace("First");
        let other = make_workspace("Other");
        let before = rt.call("layout.get", json!({})).unwrap();
        assert!(before["model"]["workspaces"][0].get("color").is_none());

        let defaults = |params| rt.call("workspace.defaults", params);
        defaults(json!({
            "workspace": workspace, "color": "#234aBc", "cwd": dir, "env": {"PROJECT": "first"}
        }))
        .unwrap();
        let invalid = defaults(json!({
            "workspace": workspace, "color": "#234", "env": {"PROJECT": "changed"}
        }));
        assert_eq!(invalid.unwrap_err().code, "invalid_params");
        defaults(json!({"workspace": workspace, "color": "#122033"})).unwrap();
        assert_eq!(
            defaults(json!({"workspace": "w404", "color": "#123456"}))
                .unwrap_err()
                .code,
            "not_found"
        );

        let after = rt.call("layout.get", json!({})).unwrap();
        assert_eq!(
            after["model"]["active_workspace"],
            before["model"]["active_workspace"]
        );
        assert_eq!(after["model"]["workspaces"][0]["color"], "#122033");
        assert_eq!(after["model"]["workspaces"][0]["cwd"], json!(dir));
        assert_eq!(after["model"]["workspaces"][0]["env"]["PROJECT"], "first");
        assert_eq!(after["model"]["workspaces"][1]["id"], other);
        assert!(after["model"]["workspaces"][1].get("color").is_none());
        let summary = rt.call("workspace.list", json!({})).unwrap();
        assert_eq!(summary[0]["color"], "#122033");
        assert_eq!(summary[1]["color"], Value::Null);
    }
    {
        let rt = Runtime::with_state(Some(state.clone()));
        let summary = rt
            .call("workspace.get", json!({"workspace": workspace}))
            .unwrap();
        assert_eq!(summary["workspace"]["color"], "#122033");
        rt.call(
            "workspace.defaults",
            json!({"workspace": workspace, "color": ""}),
        )
        .unwrap();
    }
    let rt = Runtime::with_state(Some(state));
    let summary = rt
        .call("workspace.get", json!({"workspace": workspace}))
        .unwrap();
    assert_eq!(summary["workspace"]["color"], Value::Null);
    assert_eq!(summary["workspace"]["cwd"], json!(dir));
    assert_eq!(summary["workspace"]["env_keys"], json!(["PROJECT"]));
}
