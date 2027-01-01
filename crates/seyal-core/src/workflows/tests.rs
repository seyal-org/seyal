use super::{fill::*, import::*, model::*, run::*, store::*, trust::*};
use std::collections::BTreeMap;

fn sample() -> Workflow {
    parse("name = \"Ship\"\nplace = \"project\"\npinned = true\nkey = \"s\"\nextra = 42\n[[prompts]]\nname = \"v\"\nkind = \"text\"\n[[steps]]\ncommand = \"printf '%s' {{v}}\"\n[[steps]]\ncommand = \"printf ok\"\n").unwrap()
}
#[test]
fn model_roundtrip_limits_lines_and_unknown_fields() {
    let workflow = sample();
    assert_eq!(workflow.steps.len(), 2);
    assert_eq!(workflow.prompts.len(), 1);
    assert!(workflow.pinned);
    assert_eq!(workflow.key.as_deref(), Some("s"));
    assert!(workflow.source().contains("extra = 42"));
    let warnings = single("printf '%s' {{missing}} {{v}}", "text");
    assert_eq!(warnings.warnings.len(), 1);
    assert_eq!(warnings.warnings[0].line, 7);
    assert!(warnings.warnings[0].message.contains("Declare it"));
    let broken = parse("name = \"x\"\nplace = \"mac\"\n[[steps]]\ncommand = [\n");
    assert!(matches!(broken, Err(Error::Invalid { line: 4, .. })));
    let duplicate = parse(
        "name=\"x\"\nplace=\"mac\"\n[[prompts]]\nname=\"x\"\nkind=\"text\"\n[[prompts]]\nname=\"x\"\nkind=\"text\"\n[[steps]]\ncommand=\"x\"",
    );
    assert!(matches!(duplicate, Err(Error::Invalid { line: 6, .. })));
    assert!(matches!(
        parse(&"x".repeat(MAX_BYTES + 1)),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        parse("name=\"x\"\nplace=\"mac\"\n[[steps]]\ncommand=\"\""),
        Err(Error::Invalid { .. })
    ));
}
fn single(command: &str, kind: &str) -> Workflow {
    let command = toml_edit::Value::from(command).to_string();
    parse(&format!("name=\"Run\"\nplace=\"mac\"\n[[prompts]]\nname=\"v\"\nkind=\"{kind}\"\n[[steps]]\ncommand={command}")).unwrap()
}
fn answer(value: &str) -> BTreeMap<String, Answer> {
    BTreeMap::from([("v".into(), Answer::Plain(value.into()))])
}
#[test]
fn substitution_is_one_shell_word_in_each_quote_context() {
    let cases = [
        "",
        "hello world",
        "'\"; $(printf bad) `printf bad`",
        "-rf",
        "unicode 🐟",
        "line\nnext",
        "\\$HOME",
        "a'b\"c",
    ];
    for context in ["{{v}}", "'{{v}}'", "\"{{v}}\"", "pre{{v}}post"] {
        let command = format!("printf '%s' {context}");
        let workflow = single(&command, "text");
        for value in cases {
            let prepared = prepare(&workflow, 0, &answer(value), Shell::Bash).unwrap();
            assert!(!prepared.command.contains("{{v}}"));
            if context == "pre{{v}}post" {
                assert!(prepared.command.contains("pre"));
            }
        }
    }
    for c in ['\0', '\r', '\u{1b}', '\u{7f}'] {
        assert!(
            prepare(
                &single("printf '%s' {{v}}", "text"),
                0,
                &answer(&c.to_string()),
                Shell::Zsh
            )
            .is_err()
        );
    }
}
#[test]
fn harmless_printf_matches_bytes_in_real_shells() {
    let mut values: Vec<String> = [
        "",
        "a b",
        "a'b\"c",
        ";$(printf bad)`printf bad`",
        "-n",
        "🐟",
        "a\nb",
        "\\$PATH",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let alphabet = [
        "a", " ", "'", "\"", ";", "$", "(", ")", "`", "\\", "\n", "🐟",
    ];
    let mut seed = 0x41u64;
    for length in 0..48 {
        let mut value = String::new();
        for _ in 0..length % 18 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            value.push_str(alphabet[(seed as usize) % alphabet.len()]);
        }
        values.push(value);
    }
    for (name, shell) in [
        ("bash", Shell::Bash),
        ("zsh", Shell::Zsh),
        ("fish", Shell::Fish),
    ] {
        let available = std::process::Command::new(name).arg("--version").output();
        if available.is_err() {
            crate::test_support::skipped(&format!("{name} is not installed"));
            continue;
        }
        for value in &values {
            for (template, prefix, suffix) in [
                ("printf '%s' {{v}}", "", ""),
                ("printf '%s' '{{v}}'", "", ""),
                ("printf '%s' \"{{v}}\"", "", ""),
                ("printf '%s' before{{v}}after", "before", "after"),
            ] {
                let prepared =
                    prepare(&single(template, "text"), 0, &answer(value), shell).unwrap();
                let output = std::process::Command::new(name)
                    .arg("-c")
                    .arg(&prepared.command)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{name}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(
                    output.stdout,
                    format!("{prefix}{value}{suffix}").as_bytes(),
                    "{name}: {template}"
                );
            }
        }
    }
}
#[test]
fn secret_is_environment_only_and_not_in_records() {
    let workflow = single("printf '%s' {{v}}", "secret");
    let secret = "private;$(no-command)";
    let prepared = prepare(
        &workflow,
        0,
        &BTreeMap::from([(
            "v".into(),
            Answer::Secret(Secret::new(secret.into()).unwrap()),
        )]),
        Shell::Bash,
    )
    .unwrap();
    assert!(!prepared.command.contains(secret));
    assert!(!format!("{:?}", workflow).contains(secret));
    assert_eq!(prepared.environment.len(), 1);
    assert_eq!(prepared.environment[0].1.expose_for_environment(), secret);
    let record = Run::new("a".repeat(64), 1).unwrap();
    let serialized = serde_json::to_string(record.record()).unwrap();
    assert!(!serialized.contains(secret));
    for (name, shell) in [
        ("bash", Shell::Bash),
        ("zsh", Shell::Zsh),
        ("fish", Shell::Fish),
    ] {
        if std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_err()
        {
            crate::test_support::skipped(&format!("{name} is not installed"));
            continue;
        }
        let prepared = prepare(
            &workflow,
            0,
            &BTreeMap::from([(
                "v".into(),
                Answer::Secret(Secret::new(secret.into()).unwrap()),
            )]),
            shell,
        )
        .unwrap();
        let mut process = std::process::Command::new(name);
        process.arg("-c").arg(prepared.command);
        for (key, value) in &prepared.environment {
            process.env(key, value.expose_for_environment());
        }
        let output = process.output().unwrap();
        assert!(
            output.status.success(),
            "{name} could not expand secret variable"
        );
        assert!(
            output.stdout == secret.as_bytes(),
            "{name} changed the secret bytes"
        );
    }
}
#[test]
fn run_failure_retry_stop_restore_and_unknown_join() {
    let workflow = parse(
        "name=\"Run\"\nplace=\"mac\"\n[[prompts]]\nname=\"v\"\nkind=\"text\"\n[[steps]]\ncommand=\"printf {{v}}\"\n[[steps]]\ncommand=\"printf ok\"\n[[steps]]\ncommand=\"printf end\"",
    )
    .unwrap();
    let mut run = Run::new(Trust::identity(&workflow, "/project"), 3).unwrap();
    assert_eq!(run.next().unwrap(), Some(0));
    run.set_answers(BTreeMap::from([("v".into(), Answer::Plain("same".into()))]))
        .unwrap();
    assert!(run.set_answers(answer("changed")).is_err());
    assert!(
        run.prepare_step(&workflow, "/project", 0, Shell::Bash)
            .unwrap()
            .command
            .contains("same")
    );
    assert!(
        run.prepare_step(&workflow, "/other", 0, Shell::Bash)
            .is_err()
    );
    run.finish(0, Some(true)).unwrap();
    assert_eq!(run.next().unwrap(), Some(1));
    assert_eq!(
        run.prepare_step(&workflow, "/project", 1, Shell::Bash)
            .unwrap()
            .command,
        "printf ok"
    );
    run.finish(1, Some(false)).unwrap();
    assert_eq!(
        run.record().steps,
        [
            StepStatus::Passed,
            StepStatus::Failed,
            StepStatus::NotStarted
        ]
    );
    assert!(run.next().is_err());
    assert_eq!(run.retry_failed().unwrap(), 1);
    assert_eq!(run.next().unwrap(), Some(1));
    assert!(
        run.prepare_step(&workflow, "/project", 1, Shell::Bash)
            .is_ok()
    );
    let stored = serde_json::to_string(run.record()).unwrap();
    let mut restored = Run::restore(serde_json::from_str(&stored).unwrap()).unwrap();
    assert_eq!(restored.record().steps[1], StepStatus::Unknown);
    assert!(
        restored
            .prepare_step(&workflow, "/project", 1, Shell::Bash)
            .is_err()
    );
    assert!(restored.next().is_err());
    restored.resolve_unknown(false).unwrap();
    restored.retry_failed().unwrap();
    restored.next().unwrap();
    restored.finish(1, None).unwrap();
    assert!(restored.next().is_err());
    restored.resolve_unknown(true).unwrap();
    assert_eq!(restored.next().unwrap(), Some(2));
    restored.stop();
    assert!(restored.next().is_err());
}
#[test]
fn trust_binds_content_project_and_production() {
    let workflow = sample();
    let mut trust = Trust::default();
    assert_eq!(
        trust.decision(&workflow, "/repo/a", false),
        TrustDecision::ShowCommands
    );
    trust.accept(&workflow, "/repo/a");
    assert_eq!(
        trust.decision(&workflow, "/repo/a", true),
        TrustDecision::AskProduction
    );
    assert_eq!(
        trust.decision(&workflow, "/repo/a", false),
        TrustDecision::Ready
    );
    assert_eq!(
        trust.decision(&workflow, "/repo/b", false),
        TrustDecision::ShowCommands
    );
    let changed = parse(&workflow.source().replace("Ship", "Ship2")).unwrap();
    assert_eq!(
        trust.decision(&changed, "/repo/a", false),
        TrustDecision::ShowCommands
    );
}
#[test]
fn private_atomic_mac_write_and_batch_import() {
    let mac = parse("name=\"Local\"\nplace=\"mac\"\n[[steps]]\ncommand=\"printf ok\"\n").unwrap();
    let path = crate::test_support::root()
        .join("workflow-test")
        .join("local.toml");
    write_mac(&path, &mac).unwrap();
    assert_eq!(read_file(&path).unwrap().source(), mac.source());
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(write_mac(&path, &sample()).is_err());
    let result = import_files([
        mac.source(),
        "broken",
        sample().source(),
        r#"{"name":"Other","commands":["printf ok"]}"#,
    ]);
    assert_eq!(result.workflows.len(), 3);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.workflows[2].steps[0].command, "printf ok");
    for (shell, entry) in [
        (HistoryShell::Zsh, ": 123:0;printf hello"),
        (HistoryShell::Bash, "printf hello"),
        (HistoryShell::Fish, "- cmd: printf hello"),
    ] {
        let imported = import_history(shell, [entry, "\0"]);
        assert_eq!(imported.workflows[0].steps[0].command, "printf hello");
        assert_eq!(imported.errors.len(), 1);
    }
}

#[test]
fn nested_expansion_refuses_unsafe_sites_and_keeps_literals() {
    let nested = single("printf '%s' \"$(printf '%s' \"{{v}}\")\"", "text");
    assert!(prepare(&nested, 0, &answer("a; touch marker"), Shell::Bash).is_ok());
    for source in [
        "printf '%s' `{{v}}`",
        "printf '%s' ${v:-{{v}}}",
        "printf '%s' $(({{v}}))",
        "printf '%s' $'{{v}}'",
        "printf '%s' $\"{{v}}\"",
        "printf '%s' <({{v}})",
        "printf '%s' <<EOF\n{{v}}\nEOF",
        "printf '%s' # {{v}}",
        "printf '%s' '{{v}}",
        "printf '%s' \"{{v}}",
    ] {
        assert!(
            prepare(&single(source, "text"), 0, &answer("a"), Shell::Bash).is_err(),
            "{source}"
        );
    }
    let literal = "printf '%s' '{{.Names}}' '{{ .X }}' '{{{' {{v}}";
    let prepared = prepare(&single(literal, "text"), 0, &answer("safe"), Shell::Bash).unwrap();
    assert!(prepared.command.contains("{{.Names}}"));
    assert!(prepared.command.contains("{{ .X }}"));
    assert!(prepared.command.contains("{{{"));
}

#[test]
fn retry_after_stop_and_restart() {
    let mut run = Run::new("a".repeat(64), 2).unwrap();
    run.next().unwrap();
    run.finish(0, Some(false)).unwrap();
    run.stop();
    assert_eq!(run.retry_failed().unwrap(), 0);
    assert_eq!(run.next().unwrap(), Some(0));
    run.finish(0, Some(false)).unwrap();
    let encoded = serde_json::to_string(run.record()).unwrap();
    let mut restored = Run::restore(serde_json::from_str(&encoded).unwrap()).unwrap();
    assert_eq!(restored.retry_failed().unwrap(), 0);
    assert_eq!(restored.next().unwrap(), Some(0));
    let mut interrupted = Run::new("b".repeat(64), 2).unwrap();
    interrupted.next().unwrap();
    interrupted.stop();
    let encoded = serde_json::to_string(interrupted.record()).unwrap();
    let mut restored = Run::restore(serde_json::from_str(&encoded).unwrap()).unwrap();
    assert!(restored.next().is_err());
    restored.resolve_unknown(false).unwrap();
    assert_eq!(restored.retry_failed().unwrap(), 0);
    assert_eq!(restored.next().unwrap(), Some(0));
}

#[test]
fn file_reader_refuses_fifo_and_project_escape() {
    let root = crate::test_support::root().join("workflow-read-test");
    std::fs::create_dir_all(&root).unwrap();
    let fifo = root.join("pipe");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(read_file(&fifo).is_err());
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let outside = root.join("outside.toml");
    std::fs::write(&outside, sample().source()).unwrap();
    std::os::unix::fs::symlink(&outside, project.join("escaped.toml")).unwrap();
    assert!(read_project_file(&project, &project.join("escaped.toml")).is_err());
}

#[test]
fn yaml_subset_imports_multiline_and_refuses_unknown() {
    let good = "name: Deploy\ndescription: Safe\ntags:\n  - release\ncommand: |\n  printf first\n  printf second\narguments:\n  - name: target\n    description: Destination\n    default_value: local\n";
    let bad = "name: Broken\ncommand: printf ok\nunexpected: value\n";
    let result = import_files([good, bad]);
    assert_eq!(result.workflows.len(), 1);
    assert_eq!(result.errors.len(), 1);
    assert!(
        result.workflows[0].steps[0]
            .command
            .contains("printf second")
    );
    assert!(
        result.workflows[0]
            .source()
            .contains("description = \"Safe\"")
    );
    assert!(
        result.workflows[0]
            .source()
            .contains("tags = [\"release\"]")
    );
    assert!(format!("{}", result.errors[0].1).contains("line 3"));
    let folded = import_files(["name: Fold\ncommand: >\n  printf first\n\n  printf second\n"]);
    assert_eq!(
        folded.workflows[0].steps[0].command,
        "printf first\nprintf second\n"
    );
}

#[test]
fn joined_steps_stop_before_next_even_with_shell_syntax() {
    for (name, shell) in [
        ("bash", Shell::Bash),
        ("zsh", Shell::Zsh),
        ("fish", Shell::Fish),
    ] {
        if std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_err()
        {
            crate::test_support::skipped(&format!("{name} is not installed"));
            continue;
        }
        for failing in [
            "false; false",
            "true || false; false",
            "false # comment",
            "false \\\n",
        ] {
            let script = super::join::join_steps(shell, &[failing, "printf MARKER"]).unwrap();
            let output = std::process::Command::new(name)
                .arg("-c")
                .arg(script)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{name}: {failing}");
            assert!(
                !output.stdout.windows(6).any(|w| w == b"MARKER"),
                "{name}: {failing}"
            );
        }
    }
}

#[path = "tests_property.rs"]
mod tests_property;

#[path = "tests_pty.rs"]
mod tests_pty;
