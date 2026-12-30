//! New Worktree and Remove Worktree through the window, with real repositories and Core (#523).

use super::*;
use crate::app::form::{Control, Kind};
use crate::app::keyboard::KeyInput;
use std::path::{Path, PathBuf};

fn key(app: &mut App, key: WinitKey) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
}

fn type_word(app: &mut App, word: &str) {
    for c in word.chars() {
        key(app, WinitKey::Character(c.to_string().into()));
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A scratch folder that is removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let base = crate::test_support::root().join(format!("wtf-{name}-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&base);
        std::fs::create_dir_all(&base).expect("dir");
        Scratch(std::fs::canonicalize(base).expect("canonical"))
    }

    fn repo(&self, name: &str) -> PathBuf {
        let dir = self.0.join(name);
        std::fs::create_dir_all(&dir).expect("repo dir");
        git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "a").expect("file");
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = crate::test_support::remove_own(&self.0);
    }
}

fn app_in(dirs: &[&Path]) -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    app.snapshot_mode = true;
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    for dir in dirs {
        app.call(
            "tab.create",
            json!({"workspace":ws,"cwd":dir,"argv":["/bin/sh","-c","sleep 60"]}),
        );
    }
    app.refresh_layout();
    app.workspace = ws;
    app
}

fn tab_count(app: &mut App) -> usize {
    app.call("tab.list", json!({}))
        .as_array()
        .map_or(0, Vec::len)
}

/// Opens the form and waits until Core's list has `repositories` entries (a pane's folder is read
/// from its process, which can lag the pane).
/// Opens the form once Core lists `repositories` (pane folders are discovered asynchronously, so a
/// loaded machine can take a while). Fails loudly rather than handing a half-ready form to the test.
fn open_form(app: &mut App, action: &str, repositories: usize) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        app.form = None;
        app.open_palette_for(action);
        app.settle_palette();
        let have = app
            .form
            .as_ref()
            .and_then(|f| f.fields.iter().find(|f| f.key == "repo"))
            .map_or(0, |f| f.options().len());
        if have >= repositories {
            return;
        }
        assert!(
            Instant::now() < end,
            "{action}: {have} of {repositories} repositories listed after 60 s"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn field<'a>(app: &'a App, key: &str) -> &'a form::Field {
    app.form
        .as_ref()
        .and_then(|f| f.fields.iter().find(|f| f.key == key))
        .unwrap_or_else(|| panic!("no field {key}"))
}

#[test]
fn a_worktree_is_created_from_a_pane_by_typing_only_its_name_and_is_shown_not_opened() {
    let scratch = Scratch::new("create");
    let (one, two) = (scratch.repo("one"), scratch.repo("two"));
    std::fs::create_dir_all(two.join("src/deep")).expect("subfolder");
    // Two panes in `two` (one in a subfolder) and one in `one`; the last tab holds the focus.
    let mut app = app_in(&[&two, &two.join("src/deep"), &one]);
    open_form(&mut app, "worktree.create", 2);
    let repo = field(&app, "repo");
    assert_eq!(repo.options().len(), 2, "each repository once");
    assert_eq!(repo.text, one.to_string_lossy(), "the focused pane's");
    let two_row = repo
        .options()
        .iter()
        .find(|c| c.value == two.to_string_lossy())
        .expect("two is listed");
    assert_eq!(two_row.label, "two");
    assert_eq!(two_row.detail.as_deref(), two.to_str(), "name beside path");
    // Only the name is typed, with no Tab: the form starts on it.
    assert_eq!(app.form.as_ref().expect("form").focus, 1);
    type_word(&mut app, "feat");
    let tabs = tab_count(&mut app);
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    let form = app.form.as_ref().expect("the result stays on screen");
    assert_eq!(form.kind, Kind::Created);
    assert_eq!(form.title, "Worktree created");
    let shown: Vec<_> = form.fields.iter().map(|f| f.text.clone()).collect();
    let channel = seyal_client::channel::DIR;
    let parent = one.join("worktrees");
    let path = if seyal_client::channel::RELEASE {
        parent.join("feat")
    } else {
        parent.join(format!(".{channel}/feat"))
    };
    assert_eq!(shown[0], "feat");
    assert_eq!(shown[1], format!("{channel}/feat"));
    assert_eq!(shown[2], path.to_string_lossy());
    assert!(path.is_dir(), "the checkout exists");
    assert_eq!(tab_count(&mut app), tabs, "nothing is opened unasked");
    // Open (focused) starts a tab in it; the form is gone.
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(app.form.is_none());
    assert_eq!(tab_count(&mut app), tabs + 1);
}

#[test]
fn done_leaves_the_result_without_opening_anything() {
    let scratch = Scratch::new("done");
    let repo = scratch.repo("r");
    let mut app = app_in(&[&repo]);
    open_form(&mut app, "worktree.create", 1);
    type_word(&mut app, "x");
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    let tabs = tab_count(&mut app);
    assert_eq!(app.form.as_ref().expect("result").cancel, "Done");
    key(&mut app, WinitKey::Named(NamedKey::Escape));
    assert!(app.form.is_none());
    assert_eq!(tab_count(&mut app), tabs);
}

#[test]
fn another_folder_can_be_typed_and_a_non_repository_keeps_the_form_with_a_clear_message() {
    let scratch = Scratch::new("other");
    let repo = scratch.repo("r");
    let plain = scratch.0.join("plain");
    std::fs::create_dir_all(&plain).expect("plain");
    let mut app = app_in(&[&repo]);
    open_form(&mut app, "worktree.create", 1);
    // Type another folder over the default (select all, then the path).
    app.form.as_mut().expect("form").fields[0].text = plain.to_string_lossy().into_owned();
    type_word(&mut app, "keepme");
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    let form = app.form.as_ref().expect("the form stays");
    assert!(!form.busy);
    assert_eq!(form.kind, Kind::Generic);
    let repo_field = field(&app, "repo");
    assert!(
        repo_field
            .error
            .as_deref()
            .is_some_and(|e| e == "This folder is not a Git repository."),
        "{:?}",
        repo_field.error
    );
    assert_eq!(repo_field.text, plain.to_string_lossy(), "what was typed");
    assert_eq!(field(&app, "name").text, "keepme");
    assert_eq!(form.focus, 0, "focus returns to the repository");
    // Fixing the folder and running again works; typing a listed repository's path is enough.
    app.form.as_mut().expect("form").fields[0].text = repo.to_string_lossy().into_owned();
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.form.as_ref().expect("result").kind, Kind::Created);
}

#[test]
fn a_refusal_that_is_not_about_the_repository_marks_the_name() {
    let scratch = Scratch::new("name");
    let repo = scratch.repo("r");
    let mut app = app_in(&[&repo]);
    app.call("worktree.create", json!({"repo": repo, "name": "dup"}));
    open_form(&mut app, "worktree.create", 1);
    type_word(&mut app, "dup");
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(field(&app, "name").error.is_some());
    assert!(field(&app, "repo").error.is_none());
    assert_eq!(field(&app, "name").text, "dup");
}

#[test]
fn remove_chooses_the_repository_then_its_worktrees() {
    let scratch = Scratch::new("remove");
    let (one, two) = (scratch.repo("one"), scratch.repo("two"));
    let mut app = app_in(&[&one, &two]);
    let made_one = app.call("worktree.create", json!({"repo": one, "name": "alpha"}));
    let made_two = app.call("worktree.create", json!({"repo": two, "name": "beta"}));
    open_form(&mut app, "worktree.remove", 2);
    // The focused pane's repository is chosen; its worktrees are the choices.
    assert_eq!(field(&app, "repo").text, two.to_string_lossy());
    let names = |app: &App| -> Vec<String> {
        field(app, "name")
            .options()
            .iter()
            .map(|c| c.value.clone())
            .collect()
    };
    assert_eq!(names(&app), ["beta"]);
    app.form.as_mut().expect("form").focus_field(0);
    // Down moves to the next repository; the worktrees follow it.
    key(&mut app, WinitKey::Named(NamedKey::ArrowDown));
    assert_eq!(field(&app, "repo").text, one.to_string_lossy());
    assert_eq!(names(&app), ["alpha"]);
    // A typed folder that is not listed makes the name a text box.
    app.form.as_mut().expect("form").fields[0].text = "/nowhere".into();
    app.form.as_mut().expect("form").field_changed(0);
    assert_eq!(field(&app, "name").control, Control::Text);
    // Back to a listed repository, choose its worktree and remove it.
    app.form.as_mut().expect("form").fields[0].text = one.to_string_lossy().into_owned();
    app.form.as_mut().expect("form").field_changed(0);
    app.form.as_mut().expect("form").focus_field(1);
    key(&mut app, WinitKey::Named(NamedKey::ArrowDown));
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    assert!(app.form.is_none(), "removed: the form is done");
    assert!(
        !Path::new(made_one["path"].as_str().expect("path")).exists(),
        "alpha is gone"
    );
    assert!(
        Path::new(made_two["path"].as_str().expect("path")).exists(),
        "beta stays"
    );
}

#[test]
fn repositories_are_read_on_the_worker_not_while_the_form_opens() {
    let scratch = Scratch::new("worker");
    let repo = scratch.repo("r");
    let mut app = app_in(&[&repo]);
    app.set_overlay(Overlay::Palette);
    let row = json!({"name": "worktree.create", "title": "New Worktree"});
    app.start_palette_action("worktree.create".into(), &row, false);
    // The listing is queued: the form is not there until the worker answered.
    assert!(app.form.is_none() && app.form_prep.is_some());
    app.settle_palette();
    assert!(app.form.is_some());
}

#[test]
fn clicking_a_listed_repository_chooses_it() {
    let scratch = Scratch::new("click");
    let (one, two) = (scratch.repo("one"), scratch.repo("two"));
    let mut app = app_in(&[&one, &two]);
    open_form(&mut app, "worktree.create", 2);
    assert_eq!(field(&app, "repo").text, two.to_string_lossy());
    // Find the second row by probing the panel, as a pointer would.
    let (width, height) = (1300.0, 820.0);
    let mut row = None;
    'scan: for y in (0..820).step_by(4) {
        for x in (0..1300).step_by(8) {
            let at = [x as f32, y as f32];
            if let Some(super::popover::FormHit::Field(0, Some(1))) =
                super::popover::form_hit(&app, width, height, at)
            {
                row = Some(at);
                break 'scan;
            }
        }
    }
    let at = row.expect("the second repository row is on screen");
    assert!(app.palette_click(width, height, at));
    assert_eq!(field(&app, "repo").text, one.to_string_lossy());
}

#[test]
fn clearing_the_repository_box_clears_the_worktrees_offered() {
    let scratch = Scratch::new("clear");
    let repo = scratch.repo("r");
    let mut app = app_in(&[&repo]);
    app.call("worktree.create", json!({"repo": repo, "name": "w"}));
    open_form(&mut app, "worktree.remove", 1);
    assert!(matches!(field(&app, "name").control, Control::Pick(_)));
    // Select all, then Backspace, in the repository box.
    app.form.as_mut().expect("form").focus_field(0);
    let form = app.form.as_mut().expect("form");
    form.key(form::FormKey::SelectAll);
    form.key(form::FormKey::Backspace);
    assert_eq!(field(&app, "repo").text, "");
    assert_eq!(
        field(&app, "name").control,
        Control::Text,
        "no stale choices"
    );
}

#[test]
fn an_action_that_never_started_frees_the_form_with_what_was_typed() {
    let scratch = Scratch::new("queue");
    let repo = scratch.repo("r");
    let mut app = app_in(&[&repo]);
    open_form(&mut app, "worktree.create", 1);
    type_word(&mut app, "kept");
    app.form.as_mut().expect("form").busy = true;
    app.launch_failed(
        "worktree.create",
        "busy",
        "Window action queue is full".into(),
    );
    let form = app.form.as_ref().expect("form stays");
    assert!(!form.busy);
    assert_eq!(field(&app, "name").text, "kept");
    assert_eq!(
        field(&app, "name").error.as_deref(),
        Some("Window action queue is full")
    );
}

#[test]
fn without_a_pane_repository_the_form_starts_on_the_repository() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    open_form(&mut app, "worktree.create", 0);
    assert_eq!(app.form.as_ref().expect("form").focus, 0);
}

#[test]
fn from_a_pane_in_a_linked_worktree_of_a_bare_repository_a_name_alone_creates_and_remove_lists() {
    let scratch = Scratch::new("bare");
    let seed = scratch.repo("seed");
    let bare = scratch.0.join("r.git");
    git(
        &scratch.0,
        &[
            "clone",
            "-q",
            "--bare",
            seed.to_str().expect("utf8"),
            "r.git",
        ],
    );
    git(&bare, &["worktree", "add", "-q", "../linked", "-b", "work"]);
    let mut app = app_in(&[&scratch.0.join("linked")]);
    open_form(&mut app, "worktree.create", 1);
    assert_eq!(field(&app, "repo").text, bare.to_string_lossy());
    type_word(&mut app, "feat");
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    let form = app.form.as_ref().expect("result");
    assert_eq!(form.kind, Kind::Created, "{:?}", field(&app, "name").error);
    let path = if seyal_client::channel::RELEASE {
        scratch.0.join("feat")
    } else {
        scratch.0.join(format!(
            ".{}-worktrees/r.git/feat",
            seyal_client::channel::DIR
        ))
    };
    assert!(path.is_dir());
    key(&mut app, WinitKey::Named(NamedKey::Escape));
    // Remove lists the worktrees of that repository, and removes the one chosen.
    open_form(&mut app, "worktree.remove", 1);
    let names: Vec<_> = field(&app, "name")
        .options()
        .iter()
        .map(|c| c.value.clone())
        .collect();
    assert_eq!(names, ["feat"], "the hand-made sibling is not offered");
    let at = names.iter().position(|n| n == "feat").expect("feat");
    let form = app.form.as_mut().expect("form");
    form.fields[1].index = at;
    form.fields[1].unset = false;
    key(&mut app, WinitKey::Named(NamedKey::Enter));
    let form_diagnostic = app.form.as_ref().map(|form| {
        format!(
            "action={} kind={:?} busy={} focus={} fields={:?}",
            form.action,
            form.kind,
            form.busy,
            form.focus,
            form.fields
                .iter()
                .map(|field| (
                    field.key.as_str(),
                    field.text.as_str(),
                    field.index,
                    field.unset,
                    field.error.as_deref()
                ))
                .collect::<Vec<_>>()
        )
    });
    assert!(
        app.form.is_none(),
        "remove stayed open: {}; feat exists={}",
        form_diagnostic.as_deref().unwrap_or("closed"),
        path.exists()
    );
    assert!(!path.exists());
}

/// A Remove-like form: a repository box over a picker of `n` worktrees.
fn many_worktrees(app: &mut App, n: usize) {
    let rows = (0..n)
        .map(|i| form::Choice::new(format!("w{i:02}"), format!("worktree-{i:02}")))
        .collect();
    let mut name = form::Field::new("name", "Name", Control::Pick(rows));
    name.optional = false;
    let choices = vec![
        form::Choice::new("/work/demo", "demo"),
        form::Choice::new("/work/notes", "notes"),
    ];
    let mut repo = form::Field::new("repo", "Repository", Control::Repository(choices));
    repo.text = "/work/demo".into();
    app.form = Some(form::Form::new(
        "worktree.remove",
        "Remove Worktree",
        "Run",
        vec![repo, name],
    ));
    app.form.as_mut().expect("form").focus_field(1);
}

/// Every pointer position (on a coarse grid) that hits something, with what it hits.
fn hits(app: &App, width: f32, height: f32) -> Vec<([f32; 2], super::popover::FormHit)> {
    let mut found = Vec::new();
    let mut y = 0.0;
    while y < height {
        let mut x = 0.0;
        while x < width {
            if let Some(h) = super::popover::form_hit(app, width, height, [x, y]) {
                found.push(([x, y], h));
            }
            x += 6.0;
        }
        y += 6.0;
    }
    found
}

/// The pointer over `at` (logical points), as the window would hold it.
fn point_at(app: &mut App, at: [f32; 2]) {
    app.pointer = (f64::from(at[0] * app.scale), f64::from(at[1] * app.scale));
}

fn rows_drawn(app: &App, width: f32, height: f32) -> std::collections::BTreeSet<usize> {
    hits(app, width, height)
        .into_iter()
        .filter_map(|(_, h)| match h {
            super::popover::FormHit::Field(1, Some(i)) => Some(i),
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_worktree_picker_scrolls_and_the_buttons_stay_in_the_window() {
    use super::popover::FormHit;
    let mut app = app_in(&[]);
    for (width, height) in [(1280.0_f32, 720.0_f32), (640.0, 500.0)] {
        many_worktrees(&mut app, 30);
        let mut seen = std::collections::BTreeSet::new();
        for step in 0..30 {
            let all = hits(&app, width, height);
            // Run and Cancel are both reachable inside the window.
            assert!(
                all.iter().any(|(_, h)| *h == FormHit::Run),
                "{width}x{height}: Run on screen at step {step}"
            );
            assert!(
                all.iter().any(|(_, h)| *h == FormHit::Cancel),
                "{width}x{height}: Cancel on screen at step {step}"
            );
            // The repository being removed from stays on screen with the picker.
            assert!(
                all.iter()
                    .any(|(_, h)| matches!(h, FormHit::Field(0, _) | FormHit::Choose(0))),
                "{width}x{height}: repository field on screen at step {step}"
            );
            // Only a window of rows is drawn, and the chosen one is inside it.
            let rows = rows_drawn(&app, width, height);
            assert!(rows.len() < 30, "{width}x{height}: {} rows", rows.len());
            let chosen = app.form.as_ref().expect("form").fields[1].index;
            if step > 0 {
                assert!(rows.contains(&chosen), "row {chosen} in view: {rows:?}");
            }
            seen.extend(rows);
            app.form.as_mut().expect("form").key(form::FormKey::Down);
        }
        assert_eq!(seen.len(), 30, "every row reachable by keyboard scrolling");
    }
}

#[test]
fn a_late_row_is_reached_with_the_wheel_and_a_click_alone() {
    use winit::dpi::PhysicalPosition;
    use winit::event::{MouseScrollDelta, TouchPhase};
    let mut app = app_in(&[]);
    many_worktrees(&mut app, 30);
    app.set_overlay(Overlay::Palette);
    let [_, _, width, height] = app.geometry().viewport;
    let first_row = hits(&app, width, height)
        .into_iter()
        .find_map(|(p, h)| (h == super::popover::FormHit::Field(1, Some(0))).then_some(p))
        .expect("the first row is drawn");
    point_at(&mut app, first_row);
    assert!(!rows_drawn(&app, width, height).contains(&27));
    // A mouse wheel moves whole rows.
    for _ in 0..40 {
        app.wheel_phased(MouseScrollDelta::LineDelta(0.0, -1.0), TouchPhase::Moved);
    }
    let rows = rows_drawn(&app, width, height);
    assert!(rows.contains(&29) && !rows.contains(&0), "{rows:?}");
    // A trackpad's small deltas add up; fingers down bring earlier rows back.
    let before = *rows.iter().next().expect("rows");
    let scale = f64::from(app.scale);
    for _ in 0..10 {
        app.wheel_phased(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 9.0 * scale)),
            TouchPhase::Moved,
        );
    }
    let after = *rows_drawn(&app, width, height).iter().next().expect("rows");
    assert_eq!(before - after, 3, "90 points of scroll are three rows");
    // The keyboard was never used and nothing was chosen by scrolling.
    assert!(
        app.form.as_ref().expect("form").fields[1].unset || {
            app.form.as_ref().expect("form").fields[1].index == 0
        }
    );
    let want = *rows_drawn(&app, width, height).iter().last().expect("rows");
    let at = hits(&app, width, height)
        .into_iter()
        .find_map(|(p, h)| (h == super::popover::FormHit::Field(1, Some(want))).then_some(p))
        .expect("row");
    assert!(app.palette_click(width, height, at));
    assert_eq!(app.form.as_ref().expect("form").fields[1].index, want);
    assert!(want > 6, "a row that was not on screen at first");
}

#[test]
fn a_picker_that_fits_shows_every_row_as_before() {
    for n in [7usize, 12, 15] {
        let mut app = app_in(&[]);
        many_worktrees(&mut app, n);
        let [_, _, width, height] = app.geometry().viewport;
        assert_eq!(rows_drawn(&app, width, height).len(), n, "{n} rows");
        for _ in 0..n {
            app.form.as_mut().expect("form").key(form::FormKey::Down);
            assert_eq!(rows_drawn(&app, width, height).len(), n);
        }
    }
}

#[test]
fn every_row_of_a_long_picker_can_be_clicked_after_scrolling() {
    use super::popover::FormHit;
    let mut app = app_in(&[]);
    many_worktrees(&mut app, 30);
    let (width, height) = (1280.0_f32, 720.0_f32);
    for want in [0usize, 5, 17, 29, 12] {
        // Scroll by keyboard until the row is drawn, then click it.
        let mut at = None;
        for _ in 0..30 {
            at = hits(&app, width, height)
                .into_iter()
                .find_map(|(p, h)| (h == FormHit::Field(1, Some(want))).then_some(p));
            if at.is_some() {
                break;
            }
            let form = app.form.as_mut().expect("form");
            let key = if form.fields[1].index > want {
                form::FormKey::Up
            } else {
                form::FormKey::Down
            };
            form.key(key);
        }
        let at = at.unwrap_or_else(|| panic!("row {want} never drawn"));
        assert!(app.palette_click(width, height, at));
        assert_eq!(app.form.as_ref().expect("form").fields[1].index, want);
    }
}
