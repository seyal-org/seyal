//! One rule for every scrolling list: after the wheel the selected row is one that shows, so
//! Return never acts on a row that is out of sight. Each row of [`LISTS`] builds a long list,
//! scrolls it to the end and presses Return (or looks at what Return would press).

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use winit::event::{MouseScrollDelta, TouchPhase};

use super::*;
use crate::app::cx::Show;
use crate::app::cx::cards;
use crate::app::cx::view::tests as view_tests;

/// What Return acted on, and whether that row was in sight.
type Seen = (String, bool);
type Case = (&'static str, fn() -> Seen);

const DOWN: MouseScrollDelta = MouseScrollDelta::LineDelta(0.0, -1000.0);

fn names() -> impl Iterator<Item = (usize, String)> {
    (0..40).map(|i| (i, format!("row-{i:02}")))
}

fn many_hosts() -> Vec<Value> {
    names()
        .map(|(i, name)| view_tests::host(&format!("h{i}"), &name, None, json!({})))
        .collect()
}

fn point(app: &mut App, x: f32, y: f32) {
    app.pointer = (f64::from(x * app.scale), f64::from(y * app.scale));
}

fn texts(scene: &UiScene, right_of: f32, left_of: f32) -> Vec<String> {
    scene
        .texts()
        .iter()
        .filter(|t| t.rect[0] >= right_of && t.rect[0] < left_of)
        .map(|t| t.text.clone())
        .collect()
}

fn opened_host(calls: &[(String, Value)]) -> String {
    let open = calls.iter().find(|(n, _)| n == "remote.open_session");
    open.map_or_else(String::new, |(_, p)| {
        p["host_id"].as_str().unwrap_or("").to_owned()
    })
}

fn card(pill: bool) -> Seen {
    let list: Vec<Value> = names()
        .map(|(i, name)| host(&format!("h{i}"), &name, json!({})))
        .collect();
    let words = json!({"scopes": [{"id": "ssh", "words": ["ssh"]}]});
    let mut app = opened_with(hosts(&list).with("palette.scopes", words));
    if pill {
        pill_in(&mut app, "ssh");
    }
    app.cx_wheel(DOWN);
    let layout = draw::layout(&app, &items(&app));
    let shown: Vec<Target> = layout.hit_rows().cloned().collect();
    enter(&mut app, ModifiersState::empty());
    let opened = opened_host(sent(&app));
    let seen = shown.contains(&Target::Host(opened.clone()));
    (opened, seen)
}

fn palette() -> Seen {
    let list: Vec<Value> = names()
        .map(|(i, name)| host(&format!("h{i}"), &name, json!({})))
        .collect();
    let words = json!({"scopes": [{"id": "ssh", "words": ["ssh"]}]});
    let mut app = opened_with(hosts(&list).with("palette.scopes", words));
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    app.push_palette_query("ssh");
    assert!(app.scopes_palette_key(&WinitKey::Named(NamedKey::Space), false));
    app.settle_palette();
    app.cx_wheel(DOWN);
    let lit = app.filtered[app.selected]["title"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let mut scene = UiScene::default();
    crate::app::popover::draw_overlay(&app, &mut scene, 1280.0, 720.0);
    let seen = texts(&scene, 0.0, 1280.0).contains(&lit);
    (lit, seen)
}

fn view_hosts() -> Seen {
    let mut app = view_tests::opened_with(view_tests::stub_with(many_hosts()));
    point(&mut app, 500.0, 400.0);
    app.cx_wheel(DOWN);
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1488.0, 846.0);
    // The list's own column: the panel beside it names the selected host too.
    let shown = texts(&scene, 190.0, 900.0);
    view_tests::named(&mut app, NamedKey::Enter);
    let mut calls = view_tests::sent(&app).to_vec();
    calls.extend(view_tests::launched(&app).iter().cloned());
    let opened = opened_host(&calls);
    let name = format!("row-{:0>2}", opened.trim_start_matches('h'));
    let seen = shown.contains(&name);
    (opened, seen)
}

fn agent_access_page() -> Seen {
    let (asked, shown) = crate::app::cx::pages::wheel_probe();
    let seen = shown
        .iter()
        .any(|name| name.starts_with("row-") && asked.contains(name.as_str()));
    (asked, seen)
}

fn kubernetes() -> Seen {
    let (opened, drawn) = crate::app::cx::kube_page::wheel_probe();
    let seen = drawn.contains(&opened);
    (opened, seen)
}

fn import_page() -> Seen {
    let mut app = view_tests::opened_with(view_tests::stub_with(many_hosts()));
    crate::app::cx::cards::import::open_import(&mut app);
    let found: Vec<Value> = names()
        .map(|(_, name)| {
            json!({"alias": name, "status": "new", "effective":
                {"hostname": "10.1.1.1", "user": "me", "port": 22, "proxy_jump": null}})
        })
        .collect();
    app.cx_answered(
        "host.import_ssh_config",
        &json!({"path": "/etc/demo/config", "dry_run": true, "next": null, "candidates": found}),
    );
    // Tab from Save Hosts round to the first row.
    for _ in 0..8 {
        view_tests::named(&mut app, NamedKey::Tab);
        if matches!(
            app.cx.sheets.focus,
            Some(crate::app::cx::cards::Ctl::Row(_))
        ) {
            break;
        }
    }
    let before = app.ssh_import_page_picked();
    point(&mut app, 500.0, 400.0);
    app.cx_wheel(DOWN);
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1488.0, 846.0);
    let shown = texts(&scene, 190.0, 1488.0);
    let Some(crate::app::cx::cards::Ctl::Row(at)) = app.cx.sheets.focus else {
        return ("no row".into(), false);
    };
    view_tests::named(&mut app, NamedKey::Space);
    assert_ne!(app.ssh_import_page_picked(), before, "Space ticks the row");
    let name = app.ssh_import_page_rows()[at].0.clone();
    let seen = shown.contains(&name);
    (name, seen)
}

fn settings() -> Seen {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    app.wheel_probe()
}

fn inbox() -> Seen {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.animations = false;
    app.pending_requests = names()
        .map(|(i, name)| json!({"id": format!("q{i}"), "kind": "question", "title": name}))
        .collect();
    app.pending_total = 40;
    app.open_bell();
    let bounds = app.inbox_bounds();
    let entries = app.inbox_entries();
    assert!(entries.len() > 12, "{}", entries.len());
    let frame = crate::app::panels::inbox_layout(bounds, &entries, app.inbox_first).frame;
    point(&mut app, frame[0] + 20.0, frame[1] + 60.0);
    app.wheel_phased(DOWN, TouchPhase::Moved);
    let first = app.inbox_first;
    let seen = app.selected >= first
        && crate::app::panels::inbox_first(bounds, &entries, app.selected, first) == first;
    (
        format!("entry {} from {first}", app.selected),
        seen && first > 0,
    )
}

fn files_panel() -> Seen {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1488, 846);
    app.animations = false;
    app.set_panel("changes", true, false);
    let files: Vec<Value> = names()
        .chain((40..80).map(|i| (i, format!("row-{i}"))))
        .map(|(_, name)| json!({"path": name, "status": "M"}))
        .collect();
    app.panels.changes =
        crate::app::panels::parse_changes("/repo", &json!({"files": files, "diff": ""}));
    app.panels.selected = 0;
    app.panels.focus = Some(crate::app::panels::PanelFocus::Right);
    let rect = app.geometry().right_panel.expect("a right panel");
    point(&mut app, rect[0] + 30.0, rect[1] + 120.0);
    for _ in 0..50 {
        app.wheel_phased(DOWN, TouchPhase::Moved);
    }
    let (first, at) = (app.panels.first, app.panels.selected);
    let layout = crate::app::panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    let seen = first > 0 && (first..first + layout.list_rows()).contains(&at);
    (format!("file {at} from {first}"), seen)
}

fn form_list() -> Seen {
    use crate::app::form::{Choice, Control, Field, Form};
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.animations = false;
    app.set_overlay(Overlay::Palette);
    let rows = names()
        .map(|(i, name)| Choice::new(format!("w{i}"), name))
        .collect();
    let field = Field::new("name", "Name", Control::Pick(rows));
    app.form = Some(Form::new(
        "worktree.remove",
        "Remove Worktree",
        "Run",
        vec![field],
    ));
    let mut at = None;
    'find: for y in (0..720).step_by(12) {
        for x in (0..1280).step_by(40) {
            let p = [x as f32, y as f32];
            if let Some(found) = crate::app::popover::form_wheel_target(&app, 1280.0, 720.0, p) {
                at = Some((p, found));
                break 'find;
            }
        }
    }
    let (p, _) = at.expect("a long list");
    point(&mut app, p[0], p[1]);
    for _ in 0..20 {
        app.wheel_phased(DOWN, TouchPhase::Moved);
    }
    let Some((_, first, shown)) = crate::app::popover::form_wheel_target(&app, 1280.0, 720.0, p)
    else {
        return ("no list".into(), false);
    };
    let field = &app.form.as_ref().expect("form").fields[0];
    let chosen = field.index;
    // Nothing chosen is nothing Return could act on.
    let seen = first > 0 && (field.unset || (first..first + shown).contains(&chosen));
    (format!("option {chosen} from {first}"), seen)
}

fn pods() -> Seen {
    crate::app::cx::kube_page::pods_probe()
}

fn forwards_page() -> Seen {
    crate::app::cx::pages::forwards_probe(false)
}

fn forwards_tab() -> Seen {
    crate::app::cx::pages::forwards_probe(true)
}

fn keys_page() -> Seen {
    crate::app::cx::pages::keys_probe()
}

fn activity_page() -> Seen {
    crate::app::cx::pages::activity_probe()
}

fn panel_app_with_focus() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1488, 846);
    app.animations = false;
    app
}

fn over_right(app: &mut App) -> UiRect {
    let rect = app.geometry().right_panel.expect("a right panel");
    point(app, rect[0] + 30.0, rect[1] + 140.0);
    for _ in 0..80 {
        app.wheel_phased(DOWN, TouchPhase::Moved);
    }
    rect
}

fn files_tree() -> Seen {
    let mut app = panel_app_with_focus();
    app.set_panel("files", true, true);
    let entries: Vec<Value> = names()
        .chain((40..80).map(|i| (i, format!("row-{i}"))))
        .map(|(_, name)| json!({"name": name, "kind": "file"}))
        .collect();
    app.panels.files.entries = crate::app::panels::parse_entries(&json!({"entries": entries}));
    app.panels.focus = Some(crate::app::panels::PanelFocus::Right);
    let rect = over_right(&mut app);
    let (first, at) = (app.panels.files.first, app.panels.files.selected);
    let layout = crate::app::panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    let seen = first > 0 && (first..first + layout.list_rows()).contains(&at);
    (format!("entry {at} from {first}"), seen)
}

fn activity_panel() -> Seen {
    let mut app = panel_app_with_focus();
    app.set_panel("activity", true, true);
    let processes: Vec<Value> = (0..120).map(|id| json!({"id": id, "label": "w"})).collect();
    app.apply_panel_state(json!({"rows": [], "activity": {"background": processes}}));
    app.panels.focus = Some(crate::app::panels::PanelFocus::Right);
    let rect = over_right(&mut app);
    let (first, at) = (app.panels.act_first, app.panels.act_sel);
    let items = app.panels.act_items();
    let layout = crate::app::panels::right_layout(rect, app.panels.mode, app.panels.list_len());
    let seen = first > 0
        && crate::app::panels::act_keep_visible(&items, first, at, layout.list[3]) == first;
    (format!("row {at} from item {first}"), seen)
}

fn sidebar_rows() -> Seen {
    let mut app = panel_app_with_focus();
    for _ in 0..30 {
        app.new_tab();
    }
    app.panels.focus = Some(crate::app::panels::PanelFocus::Sidebar);
    app.panels.sidebar_first = 0;
    app.panels.sidebar_sel = 0;
    let rect = app.geometry().left_panel.expect("a sidebar");
    point(&mut app, rect[0] + 30.0, rect[1] + 90.0);
    for _ in 0..40 {
        app.wheel_phased(DOWN, TouchPhase::Moved);
    }
    let (first, at) = (app.panels.sidebar_first, app.panels.sidebar_sel);
    let shown = app.panels.sidebar_view(rect).visible;
    let seen = first > 0 && (first..first + shown).contains(&at);
    (format!("row {at} from {first}"), seen)
}

fn pick_list() -> Seen {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1280, 720);
    let tab = app.tab.clone();
    for (_, name) in names() {
        app.call("layout.template.save", json!({"name": name, "tab": tab}));
    }
    app.set_overlay(Overlay::Palette);
    app.query = "open saved layout".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.load")
        .expect("listed");
    view_tests_key(&mut app, NamedKey::Enter);
    app.settle_palette();
    assert!(app.pick.is_some(), "a pick list");
    app.cx_wheel(DOWN);
    let lit = app.filtered[app.selected]["title"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let mut scene = UiScene::default();
    crate::app::popover::draw_overlay(&app, &mut scene, 1280.0, 720.0);
    let seen = texts(&scene, 0.0, 1280.0).contains(&lit);
    (lit, seen)
}

fn view_tests_key(app: &mut App, key: NamedKey) {
    app.handle_key(&crate::app::keyboard::KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    });
}

/// A window short enough that the panel's and the form's controls scroll.
fn short(show: Show) -> App {
    let mut app = view_tests::app_at(1488, view_tests::stub_with(many_hosts()), show);
    app.viewport_size = (1488, 420);
    app
}

fn over_panel(app: &mut App, delta: f32) {
    point(app, 1300.0, 260.0);
    app.cx_wheel(MouseScrollDelta::LineDelta(0.0, delta));
}

/// Tab to each control in turn, scroll it away one way or the other, press Return or Space.
/// Either the keyboard has moved to a control that shows, or the hidden one is not acted on.
fn controls_out_of_sight(build: fn() -> App) -> Seen {
    use crate::app::cx::panel::{control_name, press_probe};
    let mut wrong = Vec::new();
    let mut tried = 0;
    for tabs in 1..16 {
        for delta in [-1000.0, 1000.0] {
            for key in [NamedKey::Enter, NamedKey::Space] {
                let mut app = build();
                for _ in 0..tabs {
                    view_tests::named(&mut app, NamedKey::Tab);
                }
                let had = control_name(&app);
                over_panel(&mut app, delta);
                let (hidden, before) = press_probe(&app);
                tried += usize::from(hidden.is_some() || control_name(&app) != had);
                view_tests::named(&mut app, key);
                let (_, after) = press_probe(&app);
                if let Some(control) = hidden.filter(|_| before != after) {
                    wrong.push(format!("{tabs}: {control} {key:?}: {before} / {after}"));
                }
            }
        }
    }
    let seen = wrong.is_empty() && tried > 0;
    (format!("{tried} scrolled away; {}", wrong.join(", ")), seen)
}

fn panel_controls() -> Seen {
    controls_out_of_sight(|| {
        let mut app = short(view_tests::manage());
        view_tests::select_host(&mut app, "h1");
        // The fields are the last tab, Settings.
        crate::app::cx::panel::show_settings(&mut app);
        app
    })
}

fn new_host_controls() -> Seen {
    // With an address typed, Return in a field would save and connect.
    controls_out_of_sight(|| {
        let mut app = short(Show {
            new_host: true,
            ..view_tests::manage()
        });
        app.cx_text("db.example");
        // Every field, so that the form is long.
        crate::app::cx::panel::unfold_new_host(&mut app);
        app
    })
}

/// The Install Key card's list of keys. The test card does not scroll.
fn install_card() -> Seen {
    let mut app = view_tests::opened_with(view_tests::stub_with(many_hosts()));
    app.cx_card(cards::Card::InstallKey {
        host_id: "h1".into(),
        key: None,
    });
    let keys: Vec<Value> = names()
        .map(|(_, name)| json!({"file": format!("/home/x/.ssh/{name}"), "in_agent": false}))
        .collect();
    app.cx_answered("sshkey.list", &json!({"keys": keys, "usage": false}));
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1488.0, 846.0);
    point(&mut app, 744.0, 420.0);
    app.cx_wheel(DOWN);
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1488.0, 846.0);
    let shown = texts(&scene, 0.0, 1488.0);
    view_tests::named(&mut app, NamedKey::Enter);
    let chosen = view_tests::launched(&app)
        .iter()
        .find_map(|(_, p)| p["public_key_file"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let name = chosen
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim_end_matches(".pub")
        .to_owned();
    let seen = !name.is_empty() && shown.contains(&name);
    (name, seen)
}

/// A request card whose text scrolls: its buttons stay put, so Return presses one in sight.
fn approval_card() -> Seen {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1100, 520);
    app.animations = false;
    let detail = vec!["a line of what is asked"; 80].join("\n");
    let review = json!({"version": 1, "action": "pane.close", "asked_by": {"kind": "unknown"},
        "targets": [], "params": "{}", "approve_via": null, "risk": "high", "effect": "destroy",
        "summary": "Close a pane", "consequence": "c", "flags": []});
    app.pending_requests = vec![json!({"id": "big", "kind": "approve", "title": "Big",
        "detail": detail, "review": review})];
    let request = app.pending_requests[0].clone();
    let [_, _, w, h] = app.geometry().viewport;
    let (_, laid) = app.lay_out_card(&request, w, h);
    point(
        &mut app,
        laid.panel[0] + laid.panel[2] / 2.0,
        laid.panel[1] + laid.panel[3] / 2.0,
    );
    app.set_overlay(Overlay::Attention);
    for _ in 0..80 {
        app.wheel_phased(DOWN, TouchPhase::Moved);
    }
    let (_, laid) = app.lay_out_card(&request, w, h);
    let inside =
        |r: UiRect| r[1] >= laid.panel[1] && r[1] + r[3] <= laid.panel[1] + laid.panel[3] + 0.5;
    let buttons = laid.hits.iter().filter(|hit| inside(hit.rect)).count();
    let seen = laid.scroll > 0.0 && buttons == laid.hits.len() && buttons > 0;
    (format!("{buttons} of {} buttons", laid.hits.len()), seen)
}

/// Every scrolling list with a selection. The menus and popups (the view's and the panel's
/// menus, the pickers of New Host and the pages) use `kit::lit_after_wheel` and are covered in
/// `sweep_tests.rs`; the tab overflow in `popover_tests.rs`.
const LISTS: &[Case] = &[
    ("Quick Connect", || card(false)),
    ("Quick Connect pill", || card(true)),
    ("palette", palette),
    ("Connections list", view_hosts),
    ("Connections page list", agent_access_page),
    ("Kubernetes contexts", kubernetes),
    ("import list", import_page),
    ("Settings", settings),
    ("inbox", inbox),
    ("Changes panel", files_panel),
    ("form picker", form_list),
    ("Kubernetes pods", pods),
    ("Forwards page", forwards_page),
    ("Forwards tab of a host", forwards_tab),
    ("SSH Keys page", keys_page),
    ("Activity page", activity_page),
    ("Files panel", files_tree),
    ("Activity panel", activity_panel),
    ("sidebar rows", sidebar_rows),
    ("palette pick list", pick_list),
    ("host panel controls", panel_controls),
    ("New Host controls", new_host_controls),
    ("Install Key card", install_card),
    ("approval card", approval_card),
];

#[test]
fn return_after_the_wheel_acts_only_on_a_row_that_shows() {
    let wrong: Vec<String> = LISTS
        .iter()
        .filter_map(|(name, run)| {
            let (acted, seen) = run();
            (!seen).then(|| format!("{name}: {acted:?} is out of sight"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
