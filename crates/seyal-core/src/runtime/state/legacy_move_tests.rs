use super::*;
use crate::access::{Caller, with_caller};

#[test]
fn a_defaults_write_before_a_legacy_move_is_not_undone_with_it() {
    let rt = Runtime::new();
    let (workspace, source, destination, pane) = {
        let mut model = rt.model.locked();
        let workspace = model.create_workspace("Work").unwrap();
        let (source, pane) = model
            .create_tab_with_default(&workspace, None, "Source", "s1")
            .unwrap();
        let (destination, _) = model
            .create_tab_with_default(&workspace, None, "Destination", "s2")
            .unwrap();
        (workspace, source, destination, pane)
    };
    with_caller(Some(Caller::full()), || {
        {
            let _scope = rt.edit_call_scope();
            let _edit = rt.edit_guard("pane.move");
            let _layout = rt.st.gate.locked();
            // Order a defaults write immediately before the move's own model edit.
            rt.apply_serialized_layout("pane.move", json!({"pane":pane,"tab":destination}), |p| {
                rt.call_core(
                    "workspace.defaults",
                    json!({
                        "workspace":workspace,"env":{"P07_FIXTURE":"retained"}
                    }),
                )?;
                rt.call_core("pane.move", p)
            })
            .unwrap();
        }
        rt.call("edit.undo", json!({})).unwrap();
        {
            let mut model = rt.model.locked();
            assert_eq!(
                model.tab_id_of_pane(&pane).as_deref(),
                Some(source.as_str())
            );
            assert_eq!(
                model.ws_mut(&workspace).unwrap().env["P07_FIXTURE"],
                "retained"
            );
        }
        rt.call("edit.redo", json!({})).unwrap();
        let mut model = rt.model.locked();
        assert_eq!(
            model.tab_id_of_pane(&pane).as_deref(),
            Some(destination.as_str())
        );
        assert_eq!(
            model.ws_mut(&workspace).unwrap().env["P07_FIXTURE"],
            "retained"
        );
    });
}
