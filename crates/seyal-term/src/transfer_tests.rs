use super::*;
use std::path::PathBuf;

fn app_with_pane(rows: Value) -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.panels
        .replace_pane_rows(crate::app::panels::pane_rows(&rows));
    for (i, row) in app.panels.rows.iter().enumerate() {
        app.views.push(PaneView {
            pane: row.pane.clone(),
            session: format!("s{i}"),
            rect: [0.0, 0.0, 1.0, 1.0],
            floating: false,
        });
    }
    app
}

fn file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("seyal-transfer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, b"data").unwrap();
    path
}

fn saved_host_pane() -> Value {
    json!({"rows":[
        {"pane":"p0","title":"remote","host":"me@build.example",
         "saved_host":{"id":"h1","label":"Build host"}},
        {"pane":"p1","title":"local"},
        {"pane":"p2","title":"lost","endpoint":"unknown",
         "saved_host":{"id":"h1","label":"Build host"}},
        {"pane":"p3","title":"restored","saved_host":{"id":"h1","label":"Build host"}}]})
}

#[test]
fn a_drop_on_a_saved_host_pane_asks_first_and_sends_nothing() {
    let mut app = app_with_pane(saved_host_pane());
    let path = file("a b \u{65e5}\u{672c}.txt");
    assert!(app.drop_upload("s0", &path));
    let card = app.paste_summary.as_ref().and_then(|s| s.upload.clone());
    let card = card.expect("the upload card is up");
    assert_eq!(card.host, "Build host");
    assert_eq!(card.dir, "~", "no upload_dir: the home folder");
    assert_eq!(card.files, ["a b \u{65e5}\u{672c}.txt"]);
    assert_eq!(app.overlay, Overlay::Paste);
    assert!(app.transfer.is_none(), "nothing runs before the answer");
    // A second file of the same drop joins the same card.
    let second = file("second.txt");
    assert!(app.drop_upload("s0", &second));
    assert_eq!(
        app.paste_summary
            .as_ref()
            .unwrap()
            .upload
            .as_ref()
            .unwrap()
            .files
            .len(),
        2
    );
}

#[test]
fn cancel_on_the_upload_card_sends_nothing() {
    let mut app = app_with_pane(saved_host_pane());
    assert!(app.drop_upload("s0", &file("x.txt")));
    app.paste_finish(false);
    assert!(app.pending_upload.is_none() && app.paste_summary.is_none());
    assert!(app.transfer.is_none());
    assert!(
        app.popover_transition.is_some_and(|(_, opening)| !opening) || app.overlay == Overlay::None
    );
}

#[test]
fn local_unknown_and_restored_panes_keep_inserting_the_path() {
    let mut app = app_with_pane(saved_host_pane());
    let path = file("y.txt");
    for session in ["s1", "s2", "s3"] {
        assert!(
            !app.drop_upload(session, &path),
            "{session} is not a live saved-host pane"
        );
    }
    assert!(app.paste_summary.is_none() && app.pending_upload.is_none());
}

#[test]
fn a_folder_is_refused_in_words_not_uploaded() {
    let mut app = app_with_pane(saved_host_pane());
    assert!(app.drop_upload("s0", &std::env::temp_dir()));
    assert!(app.pending_upload.is_none());
}

#[test]
fn yes_on_the_card_runs_the_upload_and_a_refusal_is_shown() {
    let mut app = app_with_pane(saved_host_pane());
    assert!(app.drop_upload("s0", &file("z.txt")));
    // No such saved host in this test runtime: Core answers with an error, which is surfaced.
    app.paste_finish(true);
    assert!(app.transfer.is_none(), "the batch is over");
    let shown = app
        .notices
        .latest()
        .map(|n| n.text.clone())
        .unwrap_or_default();
    assert!(shown.to_lowercase().contains("z.txt"), "{shown}");
}

#[test]
fn download_is_offered_only_for_the_focused_saved_host_pane() {
    let mut app = app_with_pane(saved_host_pane());
    app.focused = "p0".into();
    let rows = app.transfer_rows();
    let row = rows
        .iter()
        .find(|r| r["name"] == "host.copy_from")
        .expect("download row");
    assert_eq!(row["title"], "Download from Build host\u{2026}");
    assert_eq!(row["preset"]["host_id"], "h1");
    for pane in ["p1", "p2", "p3"] {
        app.focused = pane.into();
        assert!(app.transfer_rows().is_empty(), "{pane}");
    }
}

#[test]
fn the_download_form_asks_for_the_remote_path_and_starts_in_downloads() {
    let mut app = app_with_pane(saved_host_pane());
    app.focused = "p0".into();
    let row = app.transfer_rows().remove(0);
    let form = crate::app::form_build::generic(&row, &Default::default());
    let keys: Vec<&str> = form.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["remote_path", "folder"]);
    assert_eq!(form.fields[1].text, super::transfer::downloads_dir());
    assert_eq!(form.preset["host_id"], "h1");
}
