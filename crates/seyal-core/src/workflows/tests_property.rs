use super::*;

#[test]
fn random_allowed_words_preserve_bytes_in_real_bash_and_zsh() {
    let alphabet: &[char] = &[
        ';', '&', '|', '<', '>', '(', ')', '$', '`', '"', '\'', '\\', '!', '*', '?', '~', '#', '{',
        '}', '\n', ' ', '🐟', 'a',
    ];
    let forms = [
        ("{{v}}", "", ""),
        ("'{{v}}'", "", ""),
        ("\"{{v}}\"", "", ""),
        ("pre{{v}}post", "pre", "post"),
        ("'pre{{v}}post'", "pre", "post"),
        ("\"pre{{v}}post\"", "pre", "post"),
        ("pre'{{v}}'post", "pre", "post"),
        ("pre\"{{v}}\"post", "pre", "post"),
    ];
    let mut seed = 0x2485_2936_u64;
    for (name, shell) in [("bash", Shell::Bash), ("zsh", Shell::Zsh)] {
        if std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_err()
        {
            crate::test_support::skipped(&format!("{name} is not installed"));
            continue;
        }
        for options in [
            "",
            "setopt RC_QUOTES EXTENDED_GLOB INTERACTIVE_COMMENTS\n",
            "unsetopt RC_QUOTES EXTENDED_GLOB INTERACTIVE_COMMENTS\n",
        ] {
            if name == "bash" && !options.is_empty() {
                continue;
            }
            for group in 0..32 {
                let mut script = String::from(options);
                let mut expected = Vec::new();
                for index in 0..64 {
                    let mut value = String::new();
                    for _ in 0..((group * 64 + index) % 27 + 1) {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        value.push(alphabet[(seed as usize) % alphabet.len()]);
                    }
                    let (word, prefix, suffix) = forms[(seed as usize) % forms.len()];
                    let variation = ["pre", "xy", "π", "z"][(seed as usize >> 4) % 4];
                    let word = word.replace("pre", variation);
                    let prefix = if prefix.is_empty() { "" } else { variation };
                    let template = format!("printf '<%s>\\n' {word}");
                    let command = prepare(&single(&template, "text"), 0, &answer(&value), shell)
                        .unwrap()
                        .command;
                    script.push_str(&command);
                    script.push('\n');
                    expected.extend_from_slice(format!("<{prefix}{value}{suffix}>\n").as_bytes());
                }
                let output = std::process::Command::new(name)
                    .arg("-fc")
                    .arg(script)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{name}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(
                    output.stdout, expected,
                    "{name}: options {options:?}, group {group}"
                );
            }
        }
    }
}

#[test]
fn random_non_argument_templates_refuse() {
    let wrappers = [
        "printf $({{v}})",
        "printf >{{v}}",
        "printf <{{v}}",
        "printf `{{v}}`",
        "printf {a,{{v}}}",
        "printf *{{v}}",
        "printf ~{{v}}",
        "printf # {{v}}",
        "eval {{v}}",
        "ssh host {{v}}",
        "printf \"$(echo {{v}})\"",
        "if true; then printf {{v}}; fi",
    ];
    for index in 0..2048 {
        let source = format!("printf safe; {}", wrappers[index % wrappers.len()]);
        assert!(parse(&single_source(&source, "text")).is_err(), "{source}");
    }
}
