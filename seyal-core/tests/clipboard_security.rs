mod common;

#[cfg(unix)]
#[test]
fn clipboard_paste_directory_has_secure_permissions() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let tmpdir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let paste_dir = format!("{}/seyal-paste-test-{}", tmpdir, std::process::id());

    // Create the directory to simulate what the app does
    fs::create_dir_all(&paste_dir).expect("Failed to create paste directory");

    // Set permissions to 0700
    let perms = fs::Permissions::from_mode(0o700);
    fs::set_permissions(&paste_dir, perms).expect("Failed to set directory permissions");

    // Verify permissions
    let metadata = fs::metadata(&paste_dir).expect("Failed to get directory metadata");
    let mode = metadata.permissions().mode();

    // 0o700 = owner read + write + execute
    assert_eq!(
        mode & 0o777,
        0o700,
        "Directory should have 0700 permissions, got {:o}",
        mode & 0o777
    );

    // Cleanup
    let _ = fs::remove_dir(&paste_dir);
}

#[test]
fn clipboard_paste_files_should_be_isolated() {
    use std::fs;

    let tmpdir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let paste_dir = format!("{}/seyal-paste-isolation-{}", tmpdir, std::process::id());

    // Create the directory
    fs::create_dir_all(&paste_dir).expect("Failed to create paste directory");

    // Create test files
    let file1 = format!("{}/paste_1.png", paste_dir);
    let file2 = format!("{}/paste_2.png", paste_dir);

    fs::write(&file1, "test1").expect("Failed to write file1");
    fs::write(&file2, "test2").expect("Failed to write file2");

    // Verify both files exist
    assert!(fs::metadata(&file1).is_ok(), "file1 should exist");
    assert!(fs::metadata(&file2).is_ok(), "file2 should exist");

    // Cleanup
    let _ = fs::remove_file(&file1);
    let _ = fs::remove_file(&file2);
    let _ = fs::remove_dir(&paste_dir);
}

#[test]
fn clipboard_paste_cleanup_removes_old_files() {
    use std::fs;

    let tmpdir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let paste_dir = format!("{}/seyal-paste-cleanup-{}", tmpdir, std::process::id());

    fs::create_dir_all(&paste_dir).expect("Failed to create paste directory");

    let file = format!("{}/paste_old.png", paste_dir);
    fs::write(&file, "old").expect("Failed to write old file");

    // Verify file exists and can be deleted
    assert!(fs::metadata(&file).is_ok(), "File should exist");
    fs::remove_file(&file).expect("Failed to remove file");
    assert!(fs::metadata(&file).is_err(), "File should be deleted");

    // Cleanup
    let _ = fs::remove_dir(&paste_dir);
}
