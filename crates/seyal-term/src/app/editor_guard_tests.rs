use std::path::Path;

// Raw terminal input may still encode and forward the program's keystrokes and committed text.
// These paths own no editable UI string and must preserve the receiving program's input protocol.
const TERMINAL_INPUT: &[(&str, &str)] = &[
    (
        "app/keyboard.rs",
        r#"self.terminal_input("session.type_text", json!({"session":session,"text":t}));"#,
    ),
    ("app/keyboard.rs", "self.send(&p);"),
];

// Exact statements that build display/export strings or paint placeholders.
const GENERATED_TEXT: &[(&str, &str)] = &[
    ("agent_ui.rs", r#"text.push_str(&format!(" ({detail})"));"#),
    (
        "app/accessibility.rs",
        "text.push_str(if cell.text.is_empty() {",
    ),
    (
        "app/field_editor.rs",
        "shown.replace_range(range, preedit);",
    ),
    (
        "app/settings_sheet/homes.rs",
        r#"text.push_str(&format!(" Could not change {}.", problems.join("; ")));"#,
    ),
    (
        "app/settings_sheet/homes.rs",
        r#"text.push_str(&format!(" {w}"));"#,
    ),
    ("app/settings_sheet/homes.rs", "text.push_str(&format!("),
    ("app/settings_sheet/mod.rs", "c.replace_range(..1, &upper);"),
    (
        "app/settings_sheet/packs.rs",
        "text.replace_range(..1, &upper);",
    ),
    (
        "confirm.rs",
        r#"text.push_str(&format!(" and {more} more"));"#,
    ),
    ("cx/forward_form.rs", "caret_index: focused.then_some(0),"),
    ("cx/install_key.rs", "line.extend(chars.drain(..));"),
    ("cx/install_key.rs", "line.extend(chars.drain(..room));"),
    (
        "cx/pages.rs",
        r#"text.push_str(reply["jsonl"].as_str().unwrap_or(""));"#,
    ),
    ("cx/view_a11y.rs", r#"text.push_str(", protected");"#),
    ("form_ui.rs", "caret_index: focused.then_some(0),"),
    ("notices.rs", "text.replace_range(..1, &upper);"),
    ("notices.rs", "text.push('.');"),
    ("pane_close.rs", "text.push(' ');"),
    ("pane_close.rs", "text.push_str(&line.text);"),
    ("panels.rs", r#"text.push_str(&format!(" since {clock}"));"#),
    (
        "panels/run_now.rs",
        r#"text.push_str(&format!(", {count} need attention"));"#,
    ),
    ("panels/run_now.rs", r#"text.push_str(", current view");"#),
    (
        "panels/run_now.rs",
        r#"text.push_str(", nothing recorded");"#,
    ),
    (
        "panels/run_now.rs",
        r#"text.push_str(&format!(". Press {}.", self.key));"#,
    ),
    ("panels/run_now.rs", r#"text.push_str(" \u{b7} ");"#),
    ("panels/run_now.rs", "text.push_str(&review);"),
    ("panels/run_now.rs", r#"value.push_str(" \u{b7} ");"#),
    ("panels/run_now.rs", "value.push_str(&format!("),
    ("quit.rs", "text.push_str(&format!("),
    ("request_layout.rs", "text.push_str(&c.title);"),
    ("request_layout.rs", r"text.push('\n');"),
    ("request_layout.rs", "text.push_str(&c.detail);"),
    (
        "request_layout.rs",
        r#"text.push_str(&format!("\nregistry description: {d}"));"#,
    ),
];

fn check_sources(root: &Path, dir: &Path, failures: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            check_sources(root, &path, failures);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            // The editor owns mutations. Files dedicated to tests only instantiate or drive it.
            if name == "text_edit.rs"
                || name.split('/').any(|part| {
                    part == "tests" || part.ends_with("_tests.rs") || part.ends_with("_tests")
                })
            {
                continue;
            }
            check_file(name, &std::fs::read_to_string(&path).unwrap(), failures);
        }
    }
}

fn check_file(name: &str, source: &str, failures: &mut Vec<String>) {
    const FIELDS: &[&str] = &[
        "query",
        "attention_query",
        "input",
        "binding_filter",
        "filter",
        "buffer",
        "field",
        "value",
        "text",
        "chars",
        "draft",
        "typed",
        "namespace",
        "answer",
    ];
    const MUTATIONS: &[&str] = &[
        "insert", "push", "push_str", "pop", "drain", "remove", "retain", "splice", "truncate",
    ];

    let mut previous = "";
    for (number, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.starts_with("//") || line.is_empty() {
            continue;
        }
        // Also recognize a receiver and its method when rustfmt separates them.
        let statement = if line.starts_with('.') {
            format!("{previous}{line}")
        } else {
            line.to_owned()
        };
        previous = line;
        let code: String = statement.chars().filter(|c| !c.is_whitespace()).collect();
        let mutates_field = code
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .any(|part| {
                part.rsplit_once('.').is_some_and(|(object, method)| {
                    MUTATIONS.contains(&method)
                        && FIELDS.contains(&object.rsplit('.').next().unwrap())
                })
            });
        let builds_caret = line.starts_with("caret_index:") && line != "caret_index: None,";
        let raw_input = line.contains(r#"self.terminal_input("session.type_text","#)
            || line == "self.send(&p);";
        if (mutates_field
            || code.contains(".replace_range(")
            || code.contains(".insert_str(")
            || builds_caret
            || raw_input)
            && !TERMINAL_INPUT
                .iter()
                .chain(GENERATED_TEXT)
                .any(|&(file, allowed)| file == name && (allowed == line || statement == allowed))
        {
            failures.push(format!("{name}:{}: {line}", number + 1));
        }
    }
}

#[test]
fn search_fields_use_the_shared_editor() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut failures = Vec::new();
    check_sources(&root, &root, &mut failures);
    failures.sort();
    assert!(
        failures.is_empty(),
        "use the shared field editor:\n{}",
        failures.join("\n")
    );
}

#[test]
fn detects_an_editor_in_any_new_path() {
    let mut failures = Vec::new();
    check_file(
        "new/search_box.rs",
        "self.query\n    .insert(at, key);\nchars.splice(at..at, text.chars());\noutput.push_str(label);",
        &mut failures,
    );
    assert_eq!(failures.len(), 2, "{failures:?}");
}
