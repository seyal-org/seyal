use super::*;

#[test]
fn interactive_history_expansion_does_not_change_values() {
    for (name, shell, args, enable) in [
        (
            "bash",
            Shell::Bash,
            vec!["--noprofile", "--norc", "-i"],
            "set -H",
        ),
        ("zsh", Shell::Zsh, vec!["-f", "-i"], "setopt BANG_HIST"),
    ] {
        if std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_err()
        {
            crate::test_support::skipped(&format!("{name} is not installed"));
            continue;
        }
        let argv: Vec<_> = std::iter::once(name)
            .chain(args)
            .map(str::to_owned)
            .collect();
        let mut spawned = crate::pty::spawn(&argv, 80, 24, None, &[]).unwrap();
        let values = ["!", "!!", "!$", "a!b"];
        let mut input = format!("{enable}\n");
        for value in values {
            let command = prepare(
                &single("printf '%s' {{v}} | od -An -tx1", "text"),
                0,
                &answer(value),
                shell,
            )
            .unwrap()
            .command;
            input.push_str(&command);
            input.push('\n');
        }
        input.push_str("exit\n");
        spawned.writer.write_all(input.as_bytes()).unwrap();
        let mut reader = spawned.reader;
        let output = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).unwrap();
            bytes
        });
        spawned.child.wait().unwrap();
        let bytes = output.join().unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for value in values {
            let hex = value
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            let found = text.lines().any(|line| {
                line.split_whitespace()
                    .filter(|word| word.len() == 2 && word.bytes().all(|b| b.is_ascii_hexdigit()))
                    .collect::<Vec<_>>()
                    .join(" ")
                    == hex
            });
            assert!(found, "{name}: missing {hex}: {text}");
        }
    }
}
