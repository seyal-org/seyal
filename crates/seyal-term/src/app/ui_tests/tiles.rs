//! Pane tiles and private command-line presentation.

use super::*;

fn tile_row(process: &str, cwd: &str, argv: &str) -> panels::PaneRow {
    panels::PaneRow {
        pane: "p1".into(),
        tab: "t1".into(),
        workspace: "w1".into(),
        title: "t".into(),
        titled: true,
        agent_title: None,
        agent_title_task: false,
        folder: "f".into(),
        cwd: Some(cwd.into()),
        repo: None,
        project: None,
        branch: None,
        focused: true,
        agent: None,
        process: Some(process.into()),
        argv: panels::Argv(argv.split_whitespace().map(str::to_owned).collect()),
        tile: None,
        status: None,
        status_source: None,
        wait: None,
        host: None,
        saved_host: None,
        endpoint_unknown: false,
        environment: None,
        kube: None,
        kube_tool: false,
        identity: Default::default(),
        attention: Default::default(),
        typed_ssh: None,
        exited: false,
        ended: None,
    }
}

#[test]
fn a_shell_takes_its_tile_from_the_folder_and_a_launcher_from_what_it_runs() {
    let dir = crate::test_support::unique_dir("retile");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "").unwrap();
    let cwd = dir.to_str().unwrap();
    let mut app = App::with_runtime(None, Runtime::new());
    app.appearance.process_icons_context = true;
    let mut managed_ssh = tile_row("", cwd, "");
    managed_ssh.process = None;
    managed_ssh.host = Some("fixture.example".into());
    let mut rows = vec![
        tile_row("-zsh", cwd, ""),
        tile_row("ssh", cwd, "ssh host"),
        tile_row("uv", cwd, "uv run --token *** pytest"),
        tile_row("zsh", "relative/path", ""),
        tile_row("htop", cwd, "htop"),
        managed_ssh,
    ];
    assert!(app.retile(&mut rows));
    let tiles: Vec<_> = rows.iter().map(|row| row.tile.as_deref()).collect();
    assert_eq!(
        tiles,
        [
            Some(":rust"),
            Some("ssh"),
            Some("pytest"),
            Some("zsh"),
            Some("htop"),
            Some("ssh")
        ],
        "only a shell at its prompt follows its folder"
    );
    assert_eq!(rows[5].process, None);
    assert!(!app.retile(&mut rows), "a second pass changes nothing");
    // The setting turns it off; the subtitle's process is Core's word either way.
    app.appearance.process_icons_context = false;
    app.retile(&mut rows);
    assert_eq!(rows[0].tile.as_deref(), Some("zsh"));
    assert_eq!(rows[0].process.as_deref(), Some("-zsh"));
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn an_agents_pane_takes_its_kinds_tile_whatever_program_it_runs() {
    use crate::app::panels::{AgentChip, PaneRow};
    let mut app = App::with_runtime(None, Runtime::new());
    let chip = |kind: Option<&str>| AgentChip {
        has_projection: false,
        projection: None,
        name: "a".into(),
        kind: kind.map(str::to_owned),
        state: "idle".into(),
        source: "observed".into(),
        message: None,
        run_id: None,
        parent_run_id: None,
        root_run_id: None,
        driver: None,
        task_id: None,
        task_status: None,
        task_parent: None,
        task_thread: None,
    };
    let mut rows: Vec<PaneRow> = ["node", "node", "node", "zsh"]
        .iter()
        .map(|p| tile_row(p, "/nonexistent-seyal-dir", ""))
        .collect();
    rows[0].agent = Some(chip(Some("claude")));
    rows[1].agent = Some(chip(Some("a-custom-kind")));
    rows[2].agent = Some(chip(None));
    for (i, row) in rows.iter_mut().enumerate() {
        row.tab = format!("t{i}");
    }
    app.retile(&mut rows);
    let tiles: Vec<_> = rows.iter().map(|r| r.tile.as_deref()).collect();
    // With no kind reported, a program the list knows keeps its own tile (the older rule).
    assert_eq!(
        tiles,
        [Some("claude"), Some(":agent"), Some("node"), Some("zsh")]
    );
    // Tabs, pane headers and toasts read the pane's tile, so they follow.
    let tab = rows[0].tab.clone();
    app.panels.replace_pane_rows(rows);
    assert_eq!(app.panels.tab_tile(&tab), Some("claude"));
}

#[test]
fn a_command_line_stays_out_of_debug_prints() {
    let mut app = App::with_runtime(None, Runtime::new());
    let mut rows = vec![tile_row(
        "uv",
        "/nonexistent-seyal-dir",
        "uv run --token *** secret-tool --password=***",
    )];
    app.retile(&mut rows);
    assert_eq!(rows[0].tile.as_deref(), Some("secret-tool"));
    let debug = format!("{:?}", rows[0]);
    assert!(
        !debug.contains("--token") && !debug.contains("--password"),
        "{debug}"
    );
}
