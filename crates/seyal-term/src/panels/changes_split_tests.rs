use super::*;

fn files(paths: &[&str]) -> Vec<ChangedFile> {
    paths
        .iter()
        .map(|p| ChangedFile {
            path: (*p).to_owned(),
            status: 'A',
        })
        .collect()
}

#[test]
fn same_names_sit_under_their_own_folders_with_deeper_files_joined() {
    let list = files(&[
        ".agents/skills/s/SKILL.md",
        ".agents/skills/s/references/commands.md",
        ".claude/skills/s/SKILL.md",
        ".claude/skills/s/references/commands.md",
        "README.md",
        "src/lib.rs",
    ]);
    let shown: Vec<String> = items(&list)
        .iter()
        .map(|item| match item {
            Item::Folder(dir) => format!("[{dir}]"),
            Item::File { name, .. } => name.clone(),
        })
        .collect();
    assert_eq!(
        shown,
        [
            "README.md",
            "[.agents/skills/s]",
            "SKILL.md",
            "references/commands.md",
            "[.claude/skills/s]",
            "SKILL.md",
            "references/commands.md",
            "[src]",
            "lib.rs",
        ]
    );
    assert_eq!(order(&items(&list)), [4, 0, 1, 2, 3, 5]);
}

#[test]
fn line_counts_leave_out_binary_files_and_a_cut_diff() {
    let diff = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n-x\n+y\n+z\n same\n\
diff --git a/pic.png b/pic.png\nBinary files a/pic.png and b/pic.png differ\n";
    let found = counts(diff, false);
    assert_eq!(found.get("a"), Some(&(2, 1)));
    assert_eq!(found.get("pic.png"), None);
    assert!(counts(diff, true).is_empty());
}

#[test]
fn five_hundred_files_list_and_scroll_to_the_last() {
    let paths: Vec<String> = (0..600).map(|i| format!("d{}/f{i}.rs", i / 7)).collect();
    let list = files(&paths.iter().map(String::as_str).collect::<Vec<_>>());
    let items = items(&list);
    let first = keep_file(&items, 0, 599, 400.0);
    assert!(
        strip(&items)
            .visible(first, 400.0)
            .contains(&item_of(&items, 599).expect("listed"))
    );
}
