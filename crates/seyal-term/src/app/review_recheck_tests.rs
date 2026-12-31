//! Regressions from the second check: the box and sheet beside a request card, a lost reply,
//! names that cannot be given back, two checkouts, and drafts.

use super::super::panels::{
    ChangedFile, Changes, ReviewHit, panel_layout, parse_changes, review_hit,
};
use super::super::ui_tests::app_with_real_tabs;
use super::support::{boxed, click_rect, input, sent_as, sheet, type_words};
use super::*;
use crate::test_support::{remove_own, root};
use std::path::{Path, PathBuf};
use std::time::Duration;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

const REPO: &str = "/nonexistent/recheck";
const DIFF: &str = "diff --git a/a.rs b/a.rs\n@@ -1,3 +1,4 @@\n one\n+two\n three\n four\n";

fn tree(c: char) -> String {
    c.to_string().repeat(40)
}

fn app_on(repo: &str) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = Changes {
        repo: repo.into(),
        files: vec![ChangedFile {
            path: "a.rs".into(),
            status: 'M',
        }],
        diff: DIFF.into(),
        ..Changes::default()
    };
    app.panels.review.reset(repo);
    app.panels.review.tree = tree('a');
    app.panels.review.base = tree('b');
    app
}

fn app_with() -> App {
    app_on(REPO)
}

fn listing(app: &mut App, repo: &str, value: Value) {
    let ticket = app.panels.review.list_ticket;
    app.review_finished(Reply::List {
        ticket,
        repo: repo.into(),
        value,
    });
}

fn one_comment() -> Value {
    json!({"comments":[{"id":7,"file":"a.rs","line":2,"text":"check it","state":"current"}]})
}

fn agents(repo: &str) -> Value {
    json!([{"agent":"fixer","run_id":"r1","cwd":repo}])
}

fn open_box(app: &mut App, line: usize) {
    let (lines, nos) = app.panels.review_rows();
    let target = crate::app::panels::review_target(&lines, &nos, line, line).expect("a line");
    app.open_comment_form(target);
}

fn named(app: &mut App, k: NamedKey) {
    app.handle_key(&input(WinitKey::Named(k), None));
}

fn screen(app: &App) -> String {
    let view = app.views.iter().find(|v| v.pane == app.focused);
    view.and_then(|v| app.rt.screen(&v.session))
        .map_or_else(String::new, |(screen, _)| {
            screen
                .rows
                .iter()
                .flat_map(|row| row.iter().map(|cell| cell.text.clone()))
                .collect::<String>()
                .trim()
                .to_owned()
        })
}

fn settle() {
    std::thread::sleep(Duration::from_millis(250));
}

fn card(app: &mut App, focused: bool) {
    app.call(
        "approval.request",
        json!({"action":"pane.close","params":{"pane":"p1","confirm":true},
            "requested_by":"builder"}),
    );
    app.reload_pending(false);
    app.open_attention(focused);
}

/// A point of `rect` that is on screen beside the card, not under it.
fn point(app: &App, rect: [f32; 4]) -> [f32; 4] {
    let (x, w) = (rect[0], rect[2] as i32);
    (0..rect[3] as i32)
        .rev()
        .flat_map(|dy| (0..w).map(move |dx| [x + dx as f32, rect[1] + dy as f32]))
        .find(|&p| !app.card_contains(p))
        .map(|p| [p[0], p[1], 0.5, 0.5])
        .expect("room beside the card")
}

/// A window tall enough that the card leaves the lower lines free.
fn tall(app: &mut App) {
    app.viewport_size = (2600, 1800);
    let lines: String = (0..60).map(|i| format!("+l{i}\n")).collect();
    app.panels.changes.diff = format!("diff --git a/a.rs b/a.rs\n@@ -0,0 +1,60 @@\n{lines}").into();
}

/// The nothing-reaches-the-pane check, around typing.
fn typed_stays_here(app: &mut App, what: &str) {
    settle();
    let before = screen(app);
    type_words(app, "zz");
    app.ime_commit("IME".into());
    named(app, NamedKey::Enter);
    settle();
    assert_eq!(screen(app), before, "{what}: reached the pane");
}

#[test]
fn a_click_into_the_box_beside_an_unfocused_card_takes_the_keys_back() {
    let mut app = app_with();
    tall(&mut app);
    open_box(&mut app, 40);
    type_words(&mut app, "abc");
    let text = app.composer_parts().expect("the box").text;
    card(&mut app, false);
    let at = point(&app, text);
    click_rect(&mut app, at);
    assert!(app.composer_focused());
    typed_stays_here(&mut app, "the box");
    assert!(boxed(&app).editor.text().contains("zzIME"));
}

#[test]
fn a_line_is_pressed_and_the_sheet_used_beside_an_unfocused_card() {
    let mut app = app_with();
    tall(&mut app);
    card(&mut app, false);
    let rect = app.geometry().right_panel.expect("panel");
    let layout = panel_layout(rect, &app.panels);
    let number = (0..rect[3] as i32)
        .rev()
        .map(|y| [rect[0] + 26.0, rect[1] + y as f32])
        .find(|&p| {
            !app.card_contains(p)
                && matches!(
                    review_hit(&layout, &app.panels, p),
                    Some(ReviewHit::Number(_))
                )
        })
        .expect("a line number");
    // The search ran upwards: a little above the row's last pixel.
    click_rect(&mut app, [number[0], number[1] - 6.0, 2.0, 2.0]);
    assert!(app.panels.review.composer.is_some(), "a box opened");
    typed_stays_here(&mut app, "a new box");

    let mut app = app_with();
    tall(&mut app);
    listing(&mut app, REPO, one_comment());
    app.open_send_sheet(&agents(REPO));
    card(&mut app, false);
    let message = app.sheet_parts().expect("the sheet is drawn").area;
    let at = point(&app, message);
    click_rect(&mut app, at);
    assert!(app.panels.review.sheet.is_some() && app.composer_focused());
    typed_stays_here(&mut app, "the sheet");
}

/// Presses the comment count beside an unfocused card: the list opens and has the keys.
fn list_beside_card(app: &mut App) {
    tall(app);
    listing(app, REPO, one_comment());
    card(app, false);
    let rect = app.geometry().right_panel.expect("panel");
    let layout = panel_layout(rect, &app.panels);
    let count = (0..rect[3] as i32)
        .rev()
        .step_by(4)
        .flat_map(|y| (0..rect[2] as i32).step_by(6).map(move |x| (x, y)))
        .map(|(x, y)| [rect[0] + x as f32, rect[1] + y as f32])
        .find(|&p| {
            !app.card_contains(p)
                && matches!(
                    review_hit(&layout, &app.panels, p),
                    Some(ReviewHit::Comments)
                )
        })
        .expect("the comment count");
    click_rect(app, [count[0], count[1], 0.5, 0.5]);
    assert!(app.panels.review.listed(), "the list opened");
    settle();
}

#[test]
fn the_panel_keeps_its_keys_beside_an_unfocused_card() {
    let mut app = app_with();
    list_beside_card(&mut app);
    let before = screen(&app);
    named(&mut app, NamedKey::Enter);
    settle();
    assert_eq!(screen(&app), before, "Return went to the pane");
    assert!(!app.panels.review.listed(), "Return opened the comment");
}

#[test]
fn a_press_on_the_terminal_beside_an_unfocused_card_gives_it_the_keys_back() {
    let mut app = app_with();
    list_beside_card(&mut app);
    // The arrow puts the list under the keyboard, where letters and Backspace act on comments.
    named(&mut app, NamedKey::ArrowDown);
    let [_, _, w, h] = app.geometry().viewport;
    let at = [w * 0.4, h * 0.6];
    assert!(!app.card_contains(at) && app.pane_at(at).is_some());
    click_rect(&mut app, [at[0], at[1], 1.0, 1.0]);
    assert!(app.panels.focus.is_none(), "the panel let go");
    type_words(&mut app, "lesx");
    // The echo comes back in its own time.
    for _ in 0..40 {
        if screen(&app).contains("lesx") {
            break;
        }
        settle();
    }
    assert!(screen(&app).contains("lesx"), "{}", screen(&app));
    named(&mut app, NamedKey::Backspace);
    named(&mut app, NamedKey::Backspace);
    named(&mut app, NamedKey::Enter);
    settle();
    assert!(app.panels.review.listed(), "Return stayed out of the list");
    assert_eq!(app.panels.review.comments.len(), 1);
}

#[test]
fn a_press_beside_a_focused_card_takes_the_keys_from_it() {
    let mut app = app_with();
    tall(&mut app);
    open_box(&mut app, 40);
    type_words(&mut app, "abc");
    let text = app.composer_parts().expect("the box").text;
    card(&mut app, true);
    let at = point(&app, text);
    click_rect(&mut app, at);
    assert!(app.composer_focused() && !app.attention_focused);
    typed_stays_here(&mut app, "the box");
    assert_eq!(app.pending_requests.len(), 1, "nothing answered");
}

// ------------------------------------------------------------------ lost replies

#[test]
fn a_failed_listing_does_not_say_what_was_sent() {
    let mut app = app_with();
    listing(&mut app, REPO, one_comment());
    app.open_send_sheet(&agents(REPO));
    sent_as(&mut app, 50);
    // No read of the list gets an answer unless this test gives one.
    app.panels.review.listing = true;
    app.review_finished(Reply::Send {
        ticket: 50,
        value: json!({"error":{"code":"unavailable","message":"lost"}}),
    });
    app.panels.review.list_again = false;
    listing(&mut app, REPO, json!({"error":{"message":"no connection"}}));
    assert!(sheet(&app).stale, "still unknown");
    named(&mut app, NamedKey::Escape);
    app.panels.review.listing = true;
    app.open_send_sheet(&agents(REPO));
    assert!(sheet(&app).stale, "also in a new sheet");
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = remove_own(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A checkout holding `names`, each with its middle line then changed.
fn checkout(label: &str, names: &[&[u8]]) -> Scratch {
    use std::os::unix::ffi::OsStrExt;
    let dir = root().join(format!("recheck-{label}-{}", std::process::id()));
    let _ = remove_own(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let dir = std::fs::canonicalize(&dir).expect("scratch path");
    let file = |n: &[u8]| dir.join(std::ffi::OsStr::from_bytes(n));
    git(&dir, &["init", "-q", "--template=", "-b", "main"]);
    git(&dir, &["config", "user.name", "t"]);
    git(&dir, &["config", "user.email", "t@example.com"]);
    for n in names {
        std::fs::write(file(n), "1\n2\n3\n").unwrap();
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "i"]);
    for (i, n) in names.iter().enumerate() {
        std::fs::write(file(n), format!("1\nedit{i}\n3\n")).unwrap();
    }
    Scratch(dir)
}

fn read_into(app: &mut App, path: &str) {
    let value = app.call("changes.get", json!({"path": path}));
    app.show_reading(path, &value);
}

#[test]
fn comments_core_already_typed_are_not_typed_again_after_a_lost_reply() {
    let repo = checkout("twice", &[b"a.rs"]);
    let path = repo.0.to_str().unwrap().to_owned();
    let mut app = app_on(&path);
    read_into(&mut app, &path);
    open_box(&mut app, 2);
    type_words(&mut app, "once");
    app.composer_submit();
    let got = root().join(format!("recheck-got-{}", std::process::id()));
    let _ = std::fs::remove_file(&got);
    let script = format!(
        "while IFS= read -r l; do printf '%s\\n' \"$l\" >> '{}'; done",
        got.display()
    );
    app.call(
        "agent.start",
        json!({"name":"fixer","kind":"fake","cwd":path,"argv":["/bin/sh","-c",script]}),
    );
    settle();
    let running = app.call("agent.list", json!({}));
    app.open_send_sheet(&running);
    let ids = sheet(&app).ids.clone();
    assert_eq!(ids.len(), 1);
    // Core does it; the reply is lost.
    let sent = app.call(
        "review.send",
        json!({"path":path,"ids":ids,"agent":"fixer","unsent_only":true}),
    );
    assert_eq!(sent["sent"], 1, "{sent}");
    sent_as(&mut app, 90);
    // The reads after it fail too.
    app.panels.review.listing = true;
    app.review_finished(Reply::Send {
        ticket: 90,
        value: json!({"error":{"code":"unavailable","message":"lost"}}),
    });
    app.panels.review.list_again = false;
    listing(
        &mut app,
        &path,
        json!({"error":{"message":"no connection"}}),
    );
    app.modifiers = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    named(&mut app, NamedKey::Enter);
    std::thread::sleep(Duration::from_secs(1));
    let text = std::fs::read_to_string(&got).unwrap_or_default();
    assert_eq!(text.matches("Review feedback").count(), 1, "{text}");
    let _ = std::fs::remove_file(&got);
}

#[test]
fn a_comment_saved_behind_a_lost_reply_is_not_added_twice() {
    let repo = checkout("comment", &[b"a.rs"]);
    let path = repo.0.to_str().unwrap().to_owned();
    let mut app = app_on(&path);
    read_into(&mut app, &path);
    open_box(&mut app, 2);
    type_words(&mut app, "once");
    let mut params = super::support::box_params(&app);
    params["text"] = json!("once");
    // Core saves it; the reply is lost.
    let c = app.panels.review.composer.as_mut().unwrap();
    (c.busy, c.ticket) = (true, Some(70));
    assert!(app.call("review.comment", params)["id"].is_u64());
    app.review_finished(Reply::Composer {
        ticket: 70,
        value: json!({"error":{"code":"unavailable","message":"lost"}}),
    });
    app.composer_submit();
    let listed = app.call("review.list", json!({"path": path}));
    assert_eq!(listed["comments"].as_array().unwrap().len(), 1, "{listed}");
}

// ------------------------------------------------------------------ names

const NAMES: [&[u8]; 8] = [
    b"main.rs",
    "main\u{200b}.rs".as_bytes(),
    b"a\nb",
    b"a\tb",
    b"bad\xff.rs",
    b"bad\xfe.rs",
    b"-rf",
    "h\u{e9}llo w.rs".as_bytes(),
];

#[test]
fn names_that_cannot_be_given_back_stay_distinct_and_are_never_acted_on() {
    // A Mac's disk refuses a name that is not UTF-8, so there is no such file to show there.
    let names: Vec<&[u8]> = NAMES
        .into_iter()
        .filter(|n| !cfg!(target_os = "macos") || std::str::from_utf8(n).is_ok())
        .collect();
    let repo = checkout("names", &names);
    let path = repo.0.to_str().unwrap().to_owned();
    let mut app = app_on(&path);
    read_into(&mut app, &path);
    let files: Vec<String> = app
        .panels
        .changes
        .files
        .iter()
        .map(|f| f.path.clone())
        .collect();
    let mut distinct = files.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), names.len(), "{files:?}");
    let usable = ["main.rs", "h\u{e9}llo w.rs"];
    let before = std::fs::read_to_string(repo.0.join("main.rs")).unwrap();
    for (i, name) in files.iter().enumerate() {
        app.open_changed_file(i);
        let (lines, nos) = app.panels.review_rows();
        let added = lines.iter().position(|l| l.1.starts_with("+edit"));
        let added = added.unwrap_or_else(|| panic!("{name:?} shows its diff: {lines:?}"));
        assert_eq!(
            lines.iter().filter(|l| l.1.starts_with('+')).count(),
            1,
            "{name:?}: only its own lines"
        );
        let header = 0;
        let ok = usable.contains(&name.as_str());
        assert_eq!(
            crate::app::panels::hunk_undoable(&app.panels, &lines, header),
            ok,
            "{name:?}: undo"
        );
        let target = crate::app::panels::review_target(&lines, &nos, added, added).unwrap();
        app.open_comment_form(target);
        assert_eq!(
            app.panels.review.composer.is_some(),
            ok,
            "{name:?}: comment"
        );
        if ok {
            type_words(&mut app, "c");
            app.composer_submit();
            assert!(app.panels.review.composer.is_none(), "{name:?} added");
        } else {
            app.review_ask_undo(added);
            assert!(app.overlay != Overlay::Confirm, "{name:?}: undo asked");
        }
    }
    let listed = app.call("review.list", json!({"path": path}));
    let mut commented: Vec<&str> = listed["comments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["file"].as_str())
        .collect();
    commented.sort_unstable();
    assert_eq!(commented, ["h\u{e9}llo w.rs", "main.rs"]);
    assert_eq!(
        std::fs::read_to_string(repo.0.join("main.rs")).unwrap(),
        before,
        "main.rs untouched"
    );
}

#[test]
fn a_name_with_a_step_up_is_refused_whole() {
    let value = json!({"files":[{"path":"../x","status":"M"},{"path":"a..b","status":"M"}],
        "diff":"diff --git a/../x b/../x\n@@ -1 +1 @@\n-a\n+b\n"});
    let changes = parse_changes(REPO, &value);
    let mut app = app_with();
    app.panels.changes = changes;
    app.open_changed_file(0);
    let (lines, nos) = app.panels.review_rows();
    assert_eq!(lines.len(), 3, "its diff still shows");
    let target = crate::app::panels::review_target(&lines, &nos, 2, 2).unwrap();
    app.open_comment_form(target);
    assert!(app.panels.review.composer.is_none());
}

// ------------------------------------------------------------------ two checkouts

fn go_to(app: &mut App, repo: &str) {
    app.review_reading(repo, &json!({"tree": tree('c')}));
    app.panels.changes.repo = repo.into();
    listing(app, repo, one_comment());
}

#[test]
fn a_send_in_one_checkout_survives_a_send_in_another() {
    let mut app = app_with();
    listing(&mut app, REPO, one_comment());
    app.open_send_sheet(&agents(REPO));
    sent_as(&mut app, 50);
    named(&mut app, NamedKey::Escape);
    go_to(&mut app, "/other");
    app.open_send_sheet(&agents("/other"));
    sent_as(&mut app, 51);
    named(&mut app, NamedKey::Escape);
    go_to(&mut app, REPO);
    assert!(app.panels.review.sending_here(), "still on its way");
    app.open_send_sheet(&agents(REPO));
    assert!(app.panels.review.sheet.is_none());
    let errors = app.notices.recent().count();
    app.review_finished(Reply::Send {
        ticket: 50,
        value: json!({"error":{"message":"late refusal"}}),
    });
    assert!(!app.panels.review.sending_here());
    assert!(
        app.notices.recent().count() > errors,
        "the failure is shown"
    );
}

#[test]
fn a_draft_kept_for_a_checkout_is_never_overwritten_by_another() {
    let mut app = app_with();
    open_box(&mut app, 2);
    type_words(&mut app, "draft B");
    named(&mut app, NamedKey::Escape);
    app.review_reading("/a", &json!({"tree": tree('c')}));
    app.panels.changes.repo = "/a".into();
    open_box(&mut app, 2);
    type_words(&mut app, "text A");
    // The view moves back by itself while writing, and the comment is added.
    app.review_reading(REPO, &json!({"tree": tree('a')}));
    app.panels.changes.repo = REPO.into();
    let c = app.panels.review.composer.as_mut().unwrap();
    (c.busy, c.ticket) = (true, Some(70));
    app.review_finished(Reply::Composer {
        ticket: 70,
        value: json!({"id": 9}),
    });
    assert_eq!(
        app.panels.review.composer.as_ref().map(|c| c.editor.text()),
        Some("draft B"),
        "B's draft is back"
    );
    open_box(&mut app, 3);
    named(&mut app, NamedKey::Escape);
    app.review_reading("/a", &json!({"tree": tree('c')}));
    let kept: Vec<&str> = app
        .composer_drafts
        .iter()
        .map(|c| c.editor.text())
        .collect();
    assert_eq!(kept, ["draft B"]);
}

// ------------------------------------------------------------------ smaller

#[test]
fn a_late_agent_list_does_not_take_the_keys_from_a_comment() {
    let mut app = app_with();
    listing(&mut app, REPO, one_comment());
    let ticket = app.panels.review.next_ticket();
    app.panels.review.agents_ticket = ticket;
    open_box(&mut app, 3);
    type_words(&mut app, "ab");
    app.review_finished(Reply::Agents {
        ticket,
        repo: REPO.into(),
        value: agents(REPO),
    });
    type_words(&mut app, "cd");
    assert!(app.panels.review.sheet.is_none());
    assert_eq!(boxed(&app).editor.text(), "abcd");
}

#[test]
fn a_draft_set_aside_is_not_left_busy_when_adding_it_fails() {
    let mut app = app_with();
    app.panels.changes.files.push(ChangedFile {
        path: "b.rs".into(),
        status: 'M',
    });
    listing(&mut app, REPO, one_comment());
    open_box(&mut app, 2);
    type_words(&mut app, "about a");
    let c = app.panels.review.composer.as_mut().unwrap();
    (c.busy, c.ticket) = (true, Some(70));
    named(&mut app, NamedKey::Escape);
    app.panels.changes.files.remove(0);
    app.review_edit(0);
    assert!(app.composer_aside.is_some());
    app.review_finished(Reply::Composer {
        ticket: 70,
        value: json!({"error":{"message":"full"}}),
    });
    assert!(!app.composer_aside.as_ref().unwrap().busy);
}

#[test]
fn a_sheet_that_leaves_the_screen_says_it_still_has_the_keys() {
    let mut app = app_with();
    listing(&mut app, REPO, one_comment());
    app.open_send_sheet(&agents(REPO));
    app.set_panel("changes", false, false);
    let changes = app.panels.changes.clone();
    app.take_changes(Changes {
        truncated: true,
        ..changes
    });
    assert!(app.panels.review.sheet.is_some());
    let said = app.notices.latest().map(|n| n.text.clone());
    assert!(
        said.as_deref()
            .is_some_and(|s| s.starts_with("Still writing")),
        "{said:?}"
    );
}
