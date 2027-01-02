use super::*;

#[test]
fn declared_references_refuse_non_argument_positions() {
    for source in [
        "printf $(printf {{v}})",
        "printf `{{v}}`",
        "printf =(echo {{v}})",
        "printf <({{v}})",
        "printf >({{v}})",
        "printf {a,{{v}}}",
        "printf *{{v}}",
        "printf ~{{v}}",
        "printf ={{v}}",
        "printf >{{v}}",
        "printf <<<{{v}}",
        "printf <<EOF\n{{v}}\nEOF",
        "printf # {{v}}",
        "printf \\\n{{v}}",
        "{{v}} arg",
        "if true; then printf {{v}}; fi",
        "case a in a) printf {{v}};; esac",
        "(printf {{v}})",
        "{ printf {{v}}; }",
        "[[ {{v}} ]]",
        "(( {{v}} ))",
        "for x in a; do printf {{v}}; done",
        "while true; do printf {{v}}; done",
        "eval {{v}}",
        "sh -c {{v}}",
        "/bin/sh -c {{v}}",
        "bash -c {{v}}",
        "zsh -c {{v}}",
        "fish -c {{v}}",
        "ssh host {{v}}",
        "su -c {{v}}",
        "xargs sh -c {{v}}",
        "\"$COMMAND\" {{v}}",
    ] {
        assert!(parse(&single_source(source, "text")).is_err(), "{source}");
    }
}

#[test]
fn argument_punctuation_and_wrapped_source_readers() {
    for source in [
        "printf '%s' --tag={{v}}",
        "printf '%s' key={{v}}",
        "printf '%s' {{v}}={{v}}",
        "printf '%s' a:{{v}}",
        "printf '%s' a,{{v}}",
        "printf '%s' a@{{v}}",
        "printf '%s' a%{{v}}",
        "printf '%s' a+{{v}}",
        "printf '%s' a/{{v}}",
        "printf '%s' a.{{v}}",
        "printf '%s' a^{{v}}",
        "printf '%s' a={{v}}",
    ] {
        assert!(parse(&single_source(source, "text")).is_ok(), "{source}");
    }
    for source in [
        "printf '%s' ={{v}}",
        "A={{v}} printf x",
        "printf '%s' ~{{v}}",
        "printf '%s' a:~{{v}}",
        "printf '%s' a=~{{v}}",
        "printf '%s' ^{{v}}",
        "printf '%s' #{{v}}",
    ] {
        assert!(parse(&single_source(source, "text")).is_err(), "{source}");
    }
    for word in [
        "sh",
        "bash",
        "zsh",
        "fish",
        "eval",
        "watch",
        "parallel",
        "doas",
        "timeout",
        "ruby",
        "php",
        "osascript",
        "tmux",
        "screen",
    ] {
        for prefix in [
            "timeout 5",
            "docker exec c",
            "kubectl exec p --",
            "doas",
            "watch",
        ] {
            let source = format!("{prefix} /usr/bin/{word} -c {{v}}").replace("{v}", "{{v}}");
            let error = parse(&single_source(&source, "text")).unwrap_err();
            assert!(error.to_string().contains(word), "{source}: {error}");
        }
    }
    assert!(parse(&single_source("printf '%s' sh {{v}}", "text")).is_err());
    assert!(parse(&single_source("docker exec c s\\h -c {{v}}", "text")).is_err());
    assert!(parse(&single_source("printf '%s' sh; printf '%s' {{v}}", "text")).is_ok());
    assert!(parse(&single_source("sh # a comment\nprintf '%s' {{v}}", "text")).is_ok());
}

#[test]
fn option_like_answers_are_prepared_with_kind_specific_handling() {
    for kind in ["file", "folder"] {
        let prepared = prepare(
            &single("printf '%s' {{v}}", kind),
            0,
            &answer("-input"),
            Shell::Bash,
        )
        .unwrap();
        assert!(prepared.command.contains("./-input"));
        assert!(prepared.notes.is_empty());
    }
    for kind in ["text", "server", "cluster", "pod"] {
        let prepared = prepare(
            &single("printf '%s' {{v}}", kind),
            0,
            &answer("-input"),
            Shell::Bash,
        )
        .unwrap();
        assert!(prepared.command.contains("'-input'"));
        assert!(
            prepared
                .notes
                .iter()
                .any(|note| note.contains("looks like an option"))
        );
    }
    let prepared = prepare(
        &single("printf '%s' {{v}}", "file"),
        0,
        &answer("normal"),
        Shell::Bash,
    )
    .unwrap();
    assert!(prepared.notes.is_empty());
    assert!(prepared.command.contains("'normal'"));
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
            &single("printf '%s' {{v}}", "folder"),
            0,
            &answer("-input"),
            shell,
        )
        .unwrap();
        let output = std::process::Command::new(name)
            .arg("-c")
            .arg(prepared.command)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"./-input");
    }
}

#[test]
fn argument_punctuation_survives_real_shell_options() {
    let templates = [
        "--tag={{v}}",
        "key={{v}}",
        "{{v}}={{v}}",
        "a:{{v}}",
        "a,{{v}}",
        "a@{{v}}",
        "a%{{v}}",
        "a+{{v}}",
        "a/{{v}}",
        "a.{{v}}",
        "a^{{v}}",
    ];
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
        let options: &[&str] = if name == "zsh" {
            &[
                "setopt RC_QUOTES EXTENDED_GLOB MAGIC_EQUAL_SUBST",
                "unsetopt RC_QUOTES EXTENDED_GLOB MAGIC_EQUAL_SUBST",
            ]
        } else {
            &[""]
        };
        for option in options {
            for template in templates {
                let value = "a b'~#";
                let source = format!("printf '%s' {template}");
                let prepared = prepare(&single(&source, "text"), 0, &answer(value), shell).unwrap();
                let expected = template.replace("{{v}}", value);
                let output = std::process::Command::new(name)
                    .arg("-c")
                    .arg(format!("{option}\n{}", prepared.command))
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{name}: {template}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(
                    output.stdout,
                    expected.as_bytes(),
                    "{name}: {option}: {template}"
                );
            }
        }
    }
}

#[test]
fn unrelated_braces_do_not_swallow_reference_and_rc_quotes_is_stable() {
    let source = "printf '<%s>\\n' '{{' 'pre{{v}}post'";
    let workflow = single(source, "text");
    let prepared = prepare(&workflow, 0, &answer("blue"), Shell::Zsh).unwrap();
    assert!(!prepared.command.contains("{{v}}"));
    for options in [
        "setopt RC_QUOTES EXTENDED_GLOB INTERACTIVE_COMMENTS",
        "unsetopt RC_QUOTES EXTENDED_GLOB INTERACTIVE_COMMENTS",
    ] {
        if std::process::Command::new("zsh")
            .arg("--version")
            .output()
            .is_err()
        {
            crate::test_support::skipped("zsh is not installed");
            return;
        }
        let output = std::process::Command::new("zsh")
            .arg("-fc")
            .arg(format!("{options}\n{}", prepared.command))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"<{{>\n<prebluepost>\n");
    }
}

#[test]
fn importer_never_guesses_or_discards_commands() {
    let toml = "name=\"x\"\nplace=\"mac\"\n[[steps]]\ncommand=\"\"\"\nname:\n\"\"\"\n";
    let result = import_files([
        (ImportFormat::Toml, toml),
        (
            ImportFormat::Json,
            r#"{"name":"x","commands":["printf A"],"steps":["printf B"]}"#,
        ),
    ]);
    assert_eq!(result.workflows.len(), 1);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.workflows[0].steps()[0].command, "name:\n");
    let duplicate = import_files([(
        ImportFormat::Json,
        r#"{"name":"x","name":"y","commands":["printf A"]}"#,
    )]);
    assert_eq!(duplicate.errors.len(), 1);
    let history = import_history(HistoryShell::Zsh, [": note && printf first; printf second"]);
    assert_eq!(
        history.workflows[0].steps()[0].command,
        ": note && printf first; printf second"
    );
}

#[test]
fn yaml_folded_indentation_and_duplicate_sections() {
    let folded =
        crate::workflows::yaml::read("name: x\ncommand: >\n  printf A\n    printf B\n").unwrap();
    assert_eq!(folded.steps()[0].command, "printf A\n  printf B\n");
    for duplicate in [
        "name: x\ntags:\n  - a\ntags:\n  - b\ncommand: ok\n",
        "name: x\narguments:\n  - name: a\narguments:\n  - name: b\ncommand: ok\n",
    ] {
        assert!(crate::workflows::yaml::read(duplicate).is_err());
    }
}

#[test]
fn project_origin_and_snapshot_cannot_be_spoofed() {
    let root = crate::test_support::root().join("review-project");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("run.toml");
    std::fs::write(
        &path,
        "name=\"x\"\nplace=\"mac\"\n[[steps]]\ncommand=\"printf ok\"",
    )
    .unwrap();
    let library = crate::workflows::library::Library::project(&root, true)
        .unwrap()
        .unwrap();
    library
        .replace("run", Some(&std::fs::read_to_string(&path).unwrap()), false)
        .unwrap();
    let loaded = library.read("run").unwrap().unwrap();
    assert_eq!(loaded.place(), Place::Project);
    assert_eq!(
        Trust::default().decision(&loaded, "/repo", false),
        TrustDecision::ShowCommands
    );
}

#[test]
fn invalid_answers_and_oversized_render_do_not_start() {
    let workflow = single("printf {{v}}", "yes_no");
    let mut run = Run::new(Trust::identity(&workflow, "/repo"), 1).unwrap();
    run.set_answers(answer("maybe")).unwrap();
    assert!(run.next_prepared(&workflow, "/repo", Shell::Bash).is_err());
    assert_eq!(run.record().steps, [StepStatus::NotStarted]);
    let oversized = single(&format!("printf {}", "{{v}}".repeat(500)), "text");
    let mut run = Run::new(Trust::identity(&oversized, "/repo"), 1).unwrap();
    run.set_answers(answer("long value")).unwrap();
    assert!(run.next_prepared(&oversized, "/repo", Shell::Bash).is_err());
    assert_eq!(run.record().steps, [StepStatus::NotStarted]);
}

#[test]
fn secrets_have_distinct_run_scoped_bindings_and_plain_values_do_not() {
    let workflow = parse("name=\"x\"\nplace=\"mac\"\n[[prompts]]\nname=\"a\"\nkind=\"secret\"\n[[prompts]]\nname=\"b\"\nkind=\"secret\"\n[[prompts]]\nname=\"c\"\nkind=\"text\"\n[[steps]]\ncommand=\"printf '%s' {{a}} {{b}} {{c}}\"\n[[steps]]\ncommand=\"printf '%s' {{b}} {{a}}\"").unwrap();
    let answers = || {
        BTreeMap::from([
            (
                "a".into(),
                Answer::Secret(Secret::new("red".into()).unwrap()),
            ),
            (
                "b".into(),
                Answer::Secret(Secret::new("blue".into()).unwrap()),
            ),
            ("c".into(), Answer::Plain("green".into())),
        ])
    };
    let first = prepare(&workflow, 0, &answers(), Shell::Bash).unwrap();
    let second = prepare(&workflow, 1, &answers(), Shell::Bash).unwrap();
    assert_eq!(first.environment.len(), 2);
    assert_eq!(second.environment.len(), 2);
    assert_ne!(first.environment[0].0, first.environment[1].0);
    assert_ne!(first.environment[0].0, second.environment[0].0);
    assert!(first.command.contains("green"));
    assert!(!first.command.contains("red"));
    assert!(!first.command.contains("blue"));
    let mut run = Run::new(Trust::identity(&workflow, "p"), 2).unwrap();
    run.set_answers(answers()).unwrap();
    let dispatched = run
        .next_prepared(&workflow, "p", Shell::Bash)
        .unwrap()
        .unwrap();
    run.finish(0, &dispatched.attempt_id, Some(true)).unwrap();
    let next = run
        .next_prepared(&workflow, "p", Shell::Bash)
        .unwrap()
        .unwrap();
    assert_eq!(
        dispatched.prepared.environment[0].0,
        next.prepared.environment[0].0
    );
    assert_ne!(
        dispatched.prepared.environment[0].0,
        dispatched.prepared.environment[1].0
    );
}

#[test]
fn project_walk_rejects_parent_symlink_and_diagnostics_use_table_spans() {
    let root = crate::test_support::root().join("review-walk");
    let inside = root.join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::write(
        inside.join("run.toml"),
        "name=\"x\"\nplace=\"mac\"\n[[steps]]\ncommand=\"printf ok\"",
    )
    .unwrap();
    std::os::unix::fs::symlink(&inside, root.join("link")).unwrap();
    let source = std::fs::read_to_string(inside.join("run.toml")).unwrap();
    let project = crate::workflows::library::Library::project(&inside, true)
        .unwrap()
        .unwrap();
    project.replace("run", Some(&source), false).unwrap();
    assert_eq!(
        project.read("run").unwrap().unwrap().place(),
        Place::Project
    );
    // A symlinked parent below the root is refused, not followed.
    let linked = root.join("linked");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(inside.join(".seyal"), linked.join(".seyal")).unwrap();
    assert!(crate::workflows::library::Library::project(&linked, false).is_err());
    let broken = parse("name=\"x\"\nplace=\"mac\"\n# [[steps]]\n[[steps]]\ncommand=3");
    assert!(matches!(broken, Err(Error::Invalid { line: 4, .. })));
}

#[test]
fn unused_prompts_leave_all_shell_bytes_unchanged() {
    let source = "name=\"x\"\nplace=\"mac\"\n[[prompts]]\nname=\"v\"\nkind=\"text\"\n[[steps]]\ncommand=\"if true; then echo $HOME; fi\"";
    let workflow = parse(source).unwrap();
    let prepared = prepare(&workflow, 0, &answer("ignored"), Shell::Zsh).unwrap();
    assert_eq!(prepared.command, "if true; then echo $HOME; fi");
    assert!(prepared.environment.is_empty());
}

#[test]
fn refusal_names_source_line_and_prevents_escaped_reference() {
    assert!(matches!(
        parse(&single_source("printf $(echo {{v}})", "text")),
        Err(Error::Invalid { line: 6, reason: _ })
    ));
    for source in ["printf \\{{v}}", "printf {{v}}#tag", "command {{v}}"] {
        assert!(parse(&single_source(source, "text")).is_err());
    }
}
