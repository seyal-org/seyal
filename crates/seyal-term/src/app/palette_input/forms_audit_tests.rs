//! P20 I5: every command of the catalogue that opens a form, built as the window builds it. The
//! audit lists what each one asks and holds the rules: the button names the action (never "Run"),
//! and no field asks for an id, JSON or milliseconds as bare text.
use super::*;
use crate::app::ui_tests::app_with_real_tabs;

fn describe(control: &Control) -> &'static str {
    match control {
        Control::Text => "text",
        Control::Multiline { .. } => "multiline",
        Control::Number { .. } => "number",
        Control::Toggle => "toggle",
        Control::Choice(_) => "choice",
        Control::Pick(_) => "pick",
        Control::Folder => "folder",
        Control::Repository(_) => "repository",
        Control::Value => "value",
    }
}

/// One line per form: action | button | field:kind,...
type Audited = (String, String, Vec<(String, String, &'static str)>);

pub(super) fn audit(app: &mut App) -> Vec<Audited> {
    let mut ids: Vec<String> = Vec::new();
    for offset in [0, 100, 200, 300] {
        let reply = app.call(
            "actions.search",
            json!({"query":"","visibility":["primary","advanced"],"catalogued":true,
                "limit":100,"offset":offset,"brief":true}),
        );
        for r in reply["results"].as_array().into_iter().flatten() {
            if let Some(id) = r["id"].as_str() {
                ids.push(id.to_owned());
            }
        }
    }
    ids.sort();
    ids.dedup();
    let ctx = app.form_context();
    let mut out = Vec::new();
    for id in ids {
        let found = app.call(
            "actions.search",
            json!({"query":id,"visibility":["primary","advanced"],"catalogued":true,"limit":20}),
        );
        let Some(row) = App::row_in_search(&found, &id) else {
            continue;
        };
        if row["args"].is_null() {
            continue;
        }
        let form = form_build::generic(&row, &ctx);
        if form.fields.is_empty() {
            continue;
        }
        let fields = form
            .fields
            .iter()
            .map(|f| (f.key.clone(), f.label.clone(), describe(&f.control)))
            .collect();
        out.push((id, form.submit.clone(), fields));
    }
    out
}

#[test]
fn p20_forms_audit_lists_every_form_and_the_button_never_says_run() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let forms = audit(&mut app);
    for (id, submit, fields) in &forms {
        eprintln!(
            "FORM {id} | {submit} | {}",
            fields
                .iter()
                .map(|(k, l, c)| format!("{k}({l}):{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert!(!submit.eq_ignore_ascii_case("run"), "{id} says Run");
    }
    eprintln!("FORMS {}", forms.len());
    assert!(forms.len() > 10);
}

#[test]
fn p20_swap_panes_offers_panes_not_ids() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let forms = audit(&mut app);
    let swap = forms
        .iter()
        .find(|f| f.0 == "pane.swap")
        .expect("Swap Panes form");
    assert!(
        swap.2.iter().all(|(_, _, kind)| *kind == "pick"),
        "{swap:?}"
    );
}
