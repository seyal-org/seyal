use super::*;

#[test]
fn legacy_commit_refuses_a_swapped_parent_for_json_and_toml() {
    let root = super::tests::tmp("transaction-parent")
        .canonicalize()
        .unwrap();
    let parent = root.join("settings");
    let moved = root.join("moved");
    let other = root.join("other");
    for dir in [&parent, &other] {
        std::fs::create_dir(dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        std::fs::write(dir.join("settings.toml"), "value = 1").unwrap();
    }
    let dir = open_settings_parent(&parent.join("settings.json"), false)
        .unwrap()
        .unwrap();
    let _lock = lock_settings(&dir).unwrap();
    let files = [("settings.json", "{}"), ("settings.toml", "value = 1")];
    let snapshots =
        files.map(|(name, _)| read_settings_at(&dir, Path::new(name), MAX_FILE).unwrap());
    std::fs::rename(&parent, &moved).unwrap();
    std::os::unix::fs::symlink(&other, &parent).unwrap();
    for ((name, contents), snapshot) in files.into_iter().zip(snapshots) {
        let error = commit_locked_settings(
            &dir,
            &parent.join(name),
            snapshot.as_ref(),
            "changed",
            MAX_FILE,
            ".seyal.bak",
            None,
        )
        .unwrap_err();
        assert_eq!(error.code, "refused");
        for directory in [&moved, &other] {
            assert_eq!(
                std::fs::read_to_string(directory.join(name)).unwrap(),
                contents
            );
            assert!(!directory.join(format!("{name}.seyal.bak")).exists());
        }
    }
}

#[test]
fn tracked_commit_refuses_a_byte_identical_replacement_during_preparation() {
    let root = super::tests::tmp("transaction-identity")
        .canonicalize()
        .unwrap();
    let target = root.join("settings.toml");
    let original = "value = 1";
    std::fs::write(&target, original).unwrap();
    let dir = open_settings_parent(&target, false).unwrap().unwrap();
    let _lock = lock_settings(&dir).unwrap();
    let snapshot = read_settings_with_identity_at(&dir, Path::new("settings.toml"), MAX_FILE)
        .unwrap()
        .unwrap();
    let error = commit_locked_settings_with(
        &dir,
        &target,
        SettingsPrior {
            snapshot: Some((snapshot.text.as_str(), snapshot.mode)),
            identity: Some(snapshot.identity),
        },
        "value = 2",
        MAX_FILE,
        ".seyal.bak",
        |_| {
            let replacement = root.join("editor-copy.toml");
            std::fs::write(&replacement, original).unwrap();
            std::fs::rename(replacement, &target).unwrap();
            Ok(None)
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "conflict");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), original);
    assert!(!root.join("settings.toml.seyal.bak").exists());
}

#[test]
fn commit_preserves_an_external_edit_after_the_snapshot() {
    let root = super::tests::tmp("transaction-update")
        .canonicalize()
        .unwrap();
    let path = root.join("settings.json");
    std::fs::write(&path, "{}").unwrap();
    let dir = open_settings_parent(&path, false).unwrap().unwrap();
    let _lock = lock_settings(&dir).unwrap();
    let snapshot = read_settings_at(&dir, Path::new("settings.json"), MAX_FILE).unwrap();
    let provider_edit = r#"{"preference":true}"#;
    std::fs::write(&path, provider_edit).unwrap();
    let error = commit_locked_settings(
        &dir,
        &path,
        snapshot.as_ref(),
        r#"{"hooks":{}}"#,
        MAX_FILE,
        ".before-seyal",
        None,
    )
    .unwrap_err();
    assert_eq!(
        error.message,
        "settings changed during the edit; nothing was written"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), provider_edit);
    assert!(!path.with_file_name("settings.json.before-seyal").exists());
}
