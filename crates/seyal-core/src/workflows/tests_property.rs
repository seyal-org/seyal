use super::*;

#[test]
fn hostile_values_are_single_words_in_real_shell_batches() {
    let alphabet: &[char] = &[
        ';', '&', '|', '<', '>', '(', ')', '$', '`', '"', '\'', '\\', '!', '*', '?', '~', '#', '{',
        '}', '\n', ' ', '🐟', 'a',
    ];
    let mut seed = 0x2485_2936_u64;
    let mut values = Vec::new();
    for index in 0..2048 {
        let mut value = String::new();
        for _ in 0..(index % 27 + 1) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            value.push(alphabet[(seed as usize) % alphabet.len()]);
        }
        values.push(value);
    }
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
        let marker = crate::test_support::root().join(format!("workflow-marker-{name}"));
        let mut values = values.clone();
        values.push(format!("a; touch {}", marker.display()));
        for template in [
            "printf '%s\\n' {{v}}",
            "printf '%s\\n' '{{v}}'",
            "printf '%s\\n' \"{{v}}\"",
            "printf '%s\\n' \"$(printf '%sX' \"{{v}}\")\"",
        ] {
            let template = format!("{template} # marker: {}", marker.display());
            let workflow = single(&template, "text");
            if template.contains("printf '%sX'") {
                for value in &values {
                    let prepared = prepare(&workflow, 0, &answer(value), shell).unwrap();
                    let mut process = std::process::Command::new(name);
                    process.arg("-c").arg(&prepared.command);
                    for (key, secret) in &prepared.environment {
                        process.env(key, secret.expose_for_environment());
                    }
                    let output = process.output().unwrap();
                    assert!(
                        output.status.success(),
                        "{name}: {}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                    assert_eq!(
                        output.stdout,
                        format!("{value}X\n").as_bytes(),
                        "{name}: nested value"
                    );
                    assert!(!marker.exists());
                }
                continue;
            }
            for group in values.chunks(64) {
                let mut script = String::new();
                let mut expected = Vec::new();
                for value in group {
                    let prepared = prepare(&workflow, 0, &answer(value), shell).unwrap();
                    script.push_str(&prepared.command);
                    script.push('\n');
                    expected.extend_from_slice(value.as_bytes());
                    expected.push(b'\n');
                }
                let output = std::process::Command::new(name)
                    .arg("-c")
                    .arg(script)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{name}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(output.stdout, expected, "{name}: {template}");
                assert!(!marker.exists(), "{name}: marker was created");
            }
        }
    }
}
