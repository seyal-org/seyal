//! F10 payload census: the serialized size of representative requests and replies, against the
//! named budgets (`docs/limits.md`). Run `cargo test --release -p seyal-core --test payload_census
//! -- --nocapture` to print the table (p50/p95/p99/max per workload and the process peak RSS).
mod common;

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use seyal_core::{mcp, runtime::Runtime};
use seyal_protocol::limits::{FrameClass, reply_class};

struct Row {
    name: String,
    class: FrameClass,
    sizes: Vec<usize>,
}

fn pct(v: &[usize], p: f64) -> usize {
    let mut s = v.to_vec();
    s.sort_unstable();
    s[(((s.len() as f64) * p).ceil() as usize).clamp(1, s.len()) - 1]
}

fn size(v: &Value) -> usize {
    serde_json::to_vec(v).unwrap().len()
}

fn peak_rss_kib() -> i64 {
    // SAFETY: getrusage fills a zeroed rusage struct we own.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointer for the duration of the call.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    if cfg!(target_os = "macos") {
        u.ru_maxrss / 1024
    } else {
        u.ru_maxrss
    }
}

fn shell(rt: &Arc<Runtime>, cols: u16, rows: u16) -> String {
    rt.call(
        "session.create",
        json!({"argv":["/bin/sh","-i"],"cols":cols,"rows":rows}),
    )
    .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn wait_for(rt: &Arc<Runtime>, s: &str, text: &str) {
    rt.call(
        "session.wait",
        json!({"session": s, "contains": text, "timeout_ms": 20000}),
    )
    .unwrap();
}

/// Fill the screen with coloured text so every cell carries attributes (the high-water case). The
/// marker is typed as `{tag}_''done` so only the output, not the echoed command line, matches it.
fn fill_screen(rt: &Arc<Runtime>, s: &str, tag: &str) {
    let cmd = format!(
        "i=0; while [ $i -lt 400 ]; do printf '\\033[3%d;4%dm%s\\033[1;4m%s\\033[0m\\n' $((i%7+1)) $(((i+3)%7+1)) 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789' 'ZYXWVU'; i=$((i+1)); done; echo {tag}_''done\n"
    );
    rt.call("session.send_text", json!({"session": s, "text": cmd}))
        .unwrap();
    wait_for(rt, s, &format!("{tag}_done"));
}

#[test]
fn payload_census_stays_within_budgets() {
    let rt = Runtime::with_state(Some(common::unique_dir("census").join("layout.json")));
    let mut rows: Vec<Row> = vec![];
    let mut record = |name: &str, method: &str, sizes: Vec<usize>| {
        rows.push(Row {
            name: name.into(),
            class: reply_class(method),
            sizes,
        });
    };

    // Small control and metadata replies.
    let sample = |rt: &Arc<Runtime>, method: &str, p: Value, n: usize| -> Vec<usize> {
        (0..n)
            .map(|_| size(&rt.call(method, p.clone()).unwrap()))
            .collect()
    };
    record(
        "core.info",
        "core.info",
        sample(&rt, "core.info", json!({}), 20),
    );
    record(
        "settings.get",
        "settings.get",
        sample(&rt, "settings.get", json!({"key":"term.paste_warning"}), 20),
    );
    record(
        "actions.list",
        "actions.list",
        sample(&rt, "actions.list", json!({}), 5),
    );
    for m in ["api.schema", "help"] {
        record(m, m, sample(&rt, m, json!({}), 3));
    }
    record(
        "plugin.list",
        "plugin.list",
        sample(&rt, "plugin.list", json!({}), 5),
    );

    // `agent.handover.preview` returns a scrubbed reply clipped to 4096 bytes plus bounded
    // identity metadata. The later review request carries the brief and selected notes, each
    // independently limited to 4096 UTF-8 bytes. Measure both encoded shapes at their declared
    // maxima; the focused handover preview tests exercise those limits at the action boundary.
    let preview_reply = json!({
        "preview_id":"a".repeat(32), "agent":"a".repeat(64),
        "pane":"p".repeat(32), "session":"s".repeat(32), "run_id":"r".repeat(64),
        "submission_generation":u64::MAX, "reply":"x".repeat(4096),
        "reply_source":"transcript", "reply_task":"t".repeat(32),
        "availability":"qualified", "expires_in_ms":120_000
    });
    record(
        "agent.handover.preview max reply shape",
        "agent.handover.preview",
        vec![size(&preview_reply)],
    );
    let reviewed_request = json!({
        "preview_id":"a".repeat(32), "from":"a".repeat(64),
        "new":{"cwd":"/".to_owned()+&"d".repeat(510)},
        "task":"b".repeat(4096), "context":{"notes":"n".repeat(4096)}
    });
    assert!(
        size(&reviewed_request) <= FrameClass::Control.limit(),
        "max reviewed brief and selected notes exceed a control frame: {} bytes",
        size(&reviewed_request)
    );

    // UI state: layout and session list with 1, 12 and 50 panes.
    let ws = rt
        .call("workspace.create", json!({"name": "census"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut panes = 0;
    let (mut layout, mut list) = (vec![], vec![]);
    for target in [1usize, 12, 50] {
        while panes < target {
            rt.call(
                "tab.create",
                json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 60"]}),
            )
            .unwrap();
            panes += 1;
        }
        layout.push(size(&rt.call("layout.get", json!({})).unwrap()));
        list.push(size(&rt.call("session.list", json!({})).unwrap()));
    }
    record("layout.get (1/12/50 panes)", "layout.get", layout);
    record("session.list (1/12/50 sessions)", "session.list", list);

    // Screens: plain 80x24, large 200x60, huge 400x120, all cells attributed.
    let mut sync_sizes = vec![];
    for (cols, nrows) in [(80u16, 24u16), (200, 60), (400, 120)] {
        let s = shell(&rt, cols, nrows);
        let tag = format!("c{cols}");
        fill_screen(&rt, &s, &tag);
        let r = rt
            .call(
                "screen.sync",
                json!({"version":1,"sessions":[{"session": s, "generation": 0}]}),
            )
            .unwrap();
        sync_sizes.push(size(&r));
        let read = rt.call("session.read", json!({"session": s})).unwrap();
        record(
            &format!("session.read {cols}x{nrows}"),
            "session.read",
            vec![size(&read)],
        );
        let scr = rt.call("session.screen", json!({"session": s})).unwrap();
        record(
            &format!("session.screen {cols}x{nrows}"),
            "session.screen",
            vec![size(&scr)],
        );
        let _ = rt.call("session.close", json!({"session": s}));
    }
    record(
        "screen.sync full 80x24/200x60/400x120",
        "screen.sync",
        sync_sizes,
    );

    // Event bursts: poll after 500 emitted events of 200 bytes each.
    for i in 0..500 {
        rt.emit("census.burst", json!({"n": i, "pad": "x".repeat(200)}));
    }
    let polled = rt
        .call("events.poll", json!({"after": 0, "timeout_ms": 0}))
        .unwrap();
    record(
        "events.poll after 500 events",
        "events.poll",
        vec![size(&polled)],
    );

    // MCP: the tools/list line an agent receives (stdout line, not a daemon frame).
    let mut call = |_: &str, _: Value| -> Result<Value, String> { Ok(json!([])) };
    let list = mcp::handle(
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        &mut call,
    )
    .unwrap();
    println!("mcp tools/list (curated) line bytes: {}", size(&list));

    // Paste and send_text request sizes the terminal produces.
    println!(
        "paste request for 1 MiB text (single frame today): {}",
        1024 * 1024 + 64
    );
    std::thread::sleep(Duration::from_millis(1));

    println!(
        "{:<44} {:>9} {:>9} {:>9} {:>9}  limit",
        "workload", "p50", "p95", "p99", "max"
    );
    for r in &rows {
        println!(
            "{:<44} {:>9} {:>9} {:>9} {:>9}  {} {}",
            r.name,
            pct(&r.sizes, 0.5),
            pct(&r.sizes, 0.95),
            pct(&r.sizes, 0.99),
            r.sizes.iter().max().unwrap(),
            r.class.name(),
            r.class.limit()
        );
    }
    println!("peak RSS of this test process: {} KiB", peak_rss_kib());
    for r in &rows {
        let max = *r.sizes.iter().max().unwrap();
        assert!(
            max <= r.class.limit(),
            "{} is {max} bytes, over the {} budget of {}",
            r.name,
            r.class.name(),
            r.class.limit()
        );
    }
}

/// Every read action that needs no argument, called empty: which replies pass the control budget
/// (they belong in the metadata class or must page).
#[test]
fn every_argumentless_read_action_reply_fits_its_class() {
    let rt = Runtime::with_state(Some(common::unique_dir("census-all").join("layout.json")));
    let mut over = vec![];
    let mut seen = 0;
    for spec in seyal_core::runtime::ACTIONS
        .iter()
        .filter(|a| a.scope == "read")
    {
        if spec.name == "events.poll" || spec.name.starts_with("screen.") {
            continue;
        }
        // Only actions that take no required argument, and never one that waits.
        let required = spec
            .params
            .trim_matches(|c| c == '{' || c == '}')
            .split(',')
            .any(|p| {
                let p = p.trim();
                !p.is_empty() && !p.contains('?')
            });
        if required {
            continue;
        }
        let Ok(v) = rt.call(spec.name, json!({})) else {
            continue;
        };
        seen += 1;
        let n = size(&v);
        if n > reply_class(spec.name).limit() {
            over.push((spec.name, n, reply_class(spec.name).name()));
        }
    }
    println!("{seen} argumentless read actions called");
    assert!(over.is_empty(), "replies over their class limit: {over:?}");
}

/// Every action that takes or returns content (text, data, output, tails, lines, bodies), with how
/// it stays inside a frame. A new action whose parameters look like content must be added here, so
/// someone decides: fits a control frame by construction, or is clamped, paged, chunked or typed
/// `too_large`. (Plugin and extension actions registered at run time are not in the registry and
/// are not covered: they are bounded only by the reply class of their name, `control`, and a typed
/// `too_large` when they pass it.)
const CONTENT_ACTIONS: &[(&str, &str)] = &[
    ("agent.reply", "bounded task or run reply text"),
    (
        "run.reply",
        "bounded live reply or one retained reply excerpt",
    ),
    (
        "agent.handover.preview",
        "scrubbed qualified reply is clipped to 4096 UTF-8 bytes; destination and hand-off fields are bounded by the control frame",
    ),
    // The request carries the content: bounded by the 64 KiB control frame (and, for the input
    // methods, by the 16 KiB message limit with `bulk.transfer` above it).
    ("session.send_text", "input message 16 KiB"),
    ("session.type_text", "input message 16 KiB"),
    (
        "session.paste",
        "input message 16 KiB; larger by bulk (1 MiB)",
    ),
    ("pane.new", "text over a message is typed in pieces"),
    (
        "kube.contexts",
        "names only: at most 300 contexts with names of at most 253 bytes and 30 recent ones with their namespaces, in a metadata frame",
    ),
    (
        "kube.open_pane",
        "a context name of at most 253 bytes and a namespace of at most 63: control frame",
    ),
    (
        "kube.pods",
        "names only: at most 300 pods with names of at most 253 bytes and 8 container names of at most 63, in a metadata frame",
    ),
    (
        "kube.exec_pane",
        "a context, namespace, pod and container name, and at most 16 command arguments of at most 1 KiB: control frame",
    ),
    (
        "kube.logs_pane",
        "a context, namespace and pod name, or a selector of at most 512 bytes: control frame",
    ),
    (
        "kube.port_forward",
        "a context, namespace and target name and at most 8 ports: control frame",
    ),
    ("pane.broadcast_text", "control frame"),
    ("agent.prompt", "32 KiB (MAX_PROMPT_BYTES)"),
    ("agent.queue_reply", "control frame"),
    (
        "activity.remote_export",
        "48 KiB page of JSON Lines measured as escaped in the reply (EXPORT_PAGE, const-checked under the control frame); `next` pages the rest",
    ),
    (
        "session.search",
        "control frame, up to 100 matches, 96-character objective excerpts and optional 160-character previews",
    ),
    ("agent.mail_send", "control frame"),
    ("agent.report", "control frame"),
    ("agent.start", "control frame"),
    ("agent.start_preset", "control frame"),
    ("agent.delegate", "control frame"),
    ("agent.handover", "control frame"),
    ("agent.task", "control frame; task text 8 KiB"),
    (
        "agent.await",
        "at most 16 tasks, each result bounded to 16 KiB (2 KiB for a handover or delegation; measured at that worst case in tests/agent_orchestration.rs)",
    ),
    (
        "agent.guide",
        "fixed guide text under 8 KiB plus a path and one command, or at most 64 worker capability entries",
    ),
    ("request.create", "control frame"),
    ("task.draft_save", "control frame"),
    ("task.create", "control frame"),
    ("task.update", "control frame"),
    ("remote.write_file", "control frame"),
    ("review.comment", "control frame"),
    ("review.edit", "control frame"),
    ("review.send", "control frame"),
    ("ship.commit", "control frame"),
    ("ship.pr", "control frame"),
    ("ship.merge", "control frame"),
    ("keys.bind", "control frame"),
    ("keys.unbind", "control frame"),
    ("keys.reset", "control frame"),
    ("keys.explain", "control frame"),
    ("theme.import", "control frame"),
    (
        "clipboard.write",
        "control frame (clipboard store is 1 MiB, per item)",
    ),
    ("clipboard.request", "control frame"),
    ("config.validate", "control frame"),
    ("config.check", "control frame"),
    (
        "workflow.check",
        "control request; definition at most 128 KiB (MAX_BYTES), rendered commands at most 96 KiB, encoded reply capped by the metadata frame",
    ),
    (
        "workflow.save",
        "control request and reply; definition at most 128 KiB (MAX_BYTES), including when called without a wire frame",
    ),
    ("tape.parse", "control frame"),
    ("tape.run", "control frame"),
    ("buffer.set", "control frame"),
    ("thread.append", "control frame"),
    ("view.from_output", "control frame"),
    ("tool.register", "control frame"),
    ("publish.commit", "control frame"),
    ("secret.set", "control frame"),
    ("pane.report", "control frame"),
    ("capture.start", "writes to a file, not a frame"),
    ("host.copy_to", "moves files on disk, not through a frame"),
    ("host.copy_from", "moves files on disk, not through a frame"),
    ("host.discover", "control frame"),
    (
        "host.list",
        "metadata listing: at most MAX_PROFILES bounded profiles; `text` is a filter",
    ),
    (
        "worktree.repositories",
        "metadata: at most 64 repositories, each with at most 64 worktrees (paths and branch names)",
    ),
    (
        "connections.environments",
        "metadata: at most 16 labels, each with at most 32 groups (48 chars) and 32 contexts (253 bytes)",
    ),
    ("pane.multi_copy", "control frame"),
    (
        "attachment.put",
        "data fits a frame; larger by bulk kind attachment (8 MiB)",
    ),
    ("bulk.transfer", "chunks of 32 KiB"),
    // The reply carries content: screen class (4 MiB), and clamped or paged to fit.
    ("pane.capture", "reply: HARD_MAX 2 MiB"),
    ("job.output", "reply: tail clamped to 512 KiB"),
    ("job.match", "reply: tail clamped to 512 KiB"),
    ("background.detail", "reply: tail at most 64 KiB"),
    ("agent.read", "reply: at most 256 KiB (MAX_READ_BYTES)"),
    (
        "thread.transcript",
        "reply: at most 20 messages, 8 KiB each and 64 KiB in all",
    ),
    (
        "browser.snapshot",
        "reply: at most 10 000 short lines (MAX_SNAPSHOT_LINES), screen class",
    ),
    (
        "browser.events",
        "reply: at most 500 items, each text and url clipped to 2000 characters",
    ),
    ("browser.eval", "reply: value clipped to 64 KiB (MAX_EVAL)"),
    ("browser.fill", "control frame"),
    ("browser.wait", "control frame"),
    ("browser.pick", "control frame"),
    ("files.preview", "reply: at most 128 KiB"),
    ("attachment.get", "reply: downloads paged at 1 MiB"),
    (
        "remote.read_file",
        "reply: files over 1 MiB refused with too_large",
    ),
    (
        "screen.sync",
        "reply: budget clamped to 3 MiB, frames per session",
    ),
    ("session.scroll", "control frame"),
    ("session.wheel", "control frame"),
    ("session.select_drag", "control frame"),
    ("session.send_key", "control frame"),
    ("work.search", "reply: limit"),
    ("actions.search", "reply: limit"),
    ("keys.list", "reply: metadata class"),
    ("keys.export", "reply: metadata class"),
    ("history.policy", "control frame"),
    ("fan.start", "control frame"),
    (
        "usage.record",
        "control frame; every text field at most 128 characters",
    ),
    (
        "connections.show",
        "a search text of at most 256 characters, a group of at most 48 and a saved host's id: control frame",
    ),
    (
        "host.read_address",
        "a typed line of at most 4096 bytes; the reply holds fields cut from it (at most 16 other options of 64 characters): control frame",
    ),
    (
        "host.typed_list",
        "metadata listing: at most 50 remembered hosts of bounded fields (names of at most 255 bytes, jump 512, two paths of 1024): control frame",
    ),
    (
        "remote.open_typed",
        "a typed line of at most 4096 bytes: control frame",
    ),
    (
        "sshkey.public_key",
        "one public key line of at most 8 KiB, its fingerprint and its path: control frame",
    ),
    (
        "host.known_hosts_path",
        "one path of at most 1024 bytes: control frame",
    ),
    (
        "token.issue",
        "control frame (the word is `kube_contexts`, a list of context names)",
    ),
];

#[test]
fn every_action_that_moves_content_has_a_reviewed_bound() {
    let words = [
        "text",
        "data",
        "output",
        "tail",
        "lines",
        "content",
        "body",
        "max_bytes",
        "download",
        "prompt",
        "diff",
        "log",
        "source",
        "payload",
        "message",
        "base64",
    ];
    let listed: std::collections::HashSet<&str> = CONTENT_ACTIONS.iter().map(|(n, _)| *n).collect();
    let registry: std::collections::HashSet<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .map(|a| a.name)
        .collect();
    let unreviewed: Vec<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .filter(|a| words.iter().any(|w| a.params.contains(w)))
        .map(|a| a.name)
        .filter(|n| !listed.contains(n))
        .collect();
    assert!(
        unreviewed.is_empty(),
        "content-moving actions with no reviewed bound: {unreviewed:?}"
    );
    let gone: Vec<&str> = listed
        .iter()
        .copied()
        .filter(|n| !registry.contains(n))
        .collect();
    assert!(
        gone.is_empty(),
        "reviewed actions that no longer exist: {gone:?}"
    );
    // A reply-bound entry is in the reply class that can hold it.
    for (name, how) in CONTENT_ACTIONS {
        if how.starts_with("reply:")
            && !name.ends_with(".search")
            && *name != "keys.list"
            && *name != "keys.export"
        {
            assert_eq!(
                reply_class(name),
                seyal_protocol::limits::FrameClass::Screen,
                "{name} returns content but is not screen class"
            );
        }
    }
}

/// Read actions that return a small, fixed-shape answer (one record, one state, a status): they
/// fit the 64 KiB control class by their shape. Every other read action is in `CONTENT_ACTIONS`
/// (reviewed bound) or is a listing/metadata/screen-class reply by `reply_class`.
const FITS_CONTROL: &[&str] = &[
    "agent.approvals",
    "browser.screenshot",
    "core.restrict",
    "core.info",
    "core.health",
    "core.hello",
    "core.auth",
    "core.status",
    // Two fixed edit labels and a revision, regardless of the amount of history.
    "edit.history",
    "packs.list",
    "policy.status",
    "usage.summary",
    "usage.export",
    "usage.budget.get",
    "usage.budget.check",
    "kube.pane_context",
    // Three scopes of at most 8 words of 24 characters.
    "palette.scopes",
    "power.status",
    "session.selection",
    "session.hyperlink_at",
    "session.hints",
    "session.prompts",
    "session.link_at",
    "session.foreground",
    "layout.rects",
    "agent.get",
    "agent.wait",
    "agent.close_impact",
    "agent.handovers",
    "agent.describe",
    "agent.blocked",
    "agent.explain",
    "agent.discover",
    "agent.auto_detect",
    "agent.presets",
    "agent.delegation",
    "agent.children",
    "agent.inbox",
    "pane.objective.get",
    "task.draft_get",
    "task.get",
    "task.next",
    "approval.status",
    "job.get",
    "job.wait",
    "fan.status",
    "ship.merge_check",
    "settings.get",
    "font.resolve",
    "work.get",
    "receipt.get",
    "artifact.verify",
    "artifact.get",
    "verify.get",
    "state.info",
    "restore.summary",
    "keys.doctor",
    "keys.mode",
    "keys.conflicts",
    "theme.resolve",
    "link.validate",
    "host.status",
    "host.check",
    "host.ports",
    "port.discover",
    "actions.describe",
    "target.resolve",
    "config.path",
    "config.issues",
    "config.defaults",
    "config.origin",
    "copymode.state",
    "plugin.info",
    "plugin.resolve_link",
    "script.args",
    "integration.inventory",
    "integration.hook_snippet",
    "adapter.get",
    "thread.recap",
    "context.get",
    "gate.status",
    "files.select",
    "repo.identity",
    "federation.arbitrate",
    "dispatch.status",
    "publish.status",
    "isolation.capabilities",
    "resource.host",
    "power.report",
    "update.check",
    "update.verify",
    "skill.topics",
    "compat.verbs",
    "server.modes",
    "view.kinds",
    "view.validate",
    "alert.tabs",
    "alert.config",
    "capability.get",
    "git.status",
    "tab.get",
    "pane.split_preview",
    "pane.neighbors",
    "sidebar.rows",
    "activity.state",
];

/// The read actions among `actions` (name, scope, description) that nobody has classified.
fn unclassified_reads<'a>(actions: &[(&'a str, &str, &str)]) -> Vec<&'a str> {
    let content: std::collections::HashSet<&str> =
        CONTENT_ACTIONS.iter().map(|(n, _)| *n).collect();
    let fits: std::collections::HashSet<&str> = FITS_CONTROL.iter().copied().collect();
    actions
        .iter()
        .filter(|(_, scope, _)| *scope == "read")
        .map(|(n, _, _)| *n)
        .filter(|n| {
            !content.contains(n)
                && !fits.contains(n)
                && reply_class(n) == seyal_protocol::limits::FrameClass::Control
        })
        .collect()
}

#[test]
fn the_classification_rule_catches_a_new_action_whatever_its_parameters_say() {
    // A made-up read action with an innocent `{path}` that returns a whole file's contents.
    let fake = [
        (
            "zz.file_contents",
            "read",
            "Returns a whole file's contents",
        ),
        ("core.info", "read", "x"),
        ("zz.write", "control", "x"),
    ];
    assert_eq!(unclassified_reads(&fake), ["zz.file_contents"]);
}

#[test]
fn every_read_action_is_classified_so_a_new_one_fails_until_someone_decides() {
    let content: std::collections::HashSet<&str> =
        CONTENT_ACTIONS.iter().map(|(n, _)| *n).collect();
    let fits: std::collections::HashSet<&str> = FITS_CONTROL.iter().copied().collect();
    let registry: std::collections::HashSet<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .map(|a| a.name)
        .collect();
    let unclassified: Vec<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .filter(|a| a.scope == "read")
        .map(|a| a.name)
        .filter(|n| {
            !content.contains(n)
                && !fits.contains(n)
                && reply_class(n) == seyal_protocol::limits::FrameClass::Control
        })
        .collect();
    assert!(
        unclassified.is_empty(),
        "read actions with no reviewed reply size (add to CONTENT_ACTIONS with its bound, to FITS_CONTROL if its answer is small and fixed in shape, or to a larger reply class): {unclassified:?}"
    );
    let gone: Vec<&str> = fits
        .iter()
        .copied()
        .filter(|n| !registry.contains(n))
        .collect();
    assert!(
        gone.is_empty(),
        "FITS_CONTROL names actions that no longer exist: {gone:?}"
    );
    // An action that returns content is never in the fits-control list.
    assert!(fits.iter().all(|n| !content.contains(n)), "listed as both");
}

#[test]
fn a_new_action_that_describes_returning_content_is_not_missed_by_its_parameters() {
    // The registry's own words: an action whose description says it returns text, a diff, a log,
    // a file or output must be in a reviewed table or a larger class, whatever its params say.
    let words = [
        "diff",
        "log",
        "output",
        "contents",
        "file",
        "transcript",
        "history",
        "capture",
        "preview",
        "snapshot",
        "export",
        "read ",
    ];
    let content: std::collections::HashSet<&str> =
        CONTENT_ACTIONS.iter().map(|(n, _)| *n).collect();
    let fits: std::collections::HashSet<&str> = FITS_CONTROL.iter().copied().collect();
    let missed: Vec<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .filter(|a| a.scope == "read")
        .filter(|a| {
            let d = a.description.to_lowercase();
            words.iter().any(|w| d.contains(w))
        })
        .map(|a| a.name)
        .filter(|n| {
            !content.contains(n)
                && !fits.contains(n)
                && reply_class(n) == seyal_protocol::limits::FrameClass::Control
        })
        .collect();
    assert!(
        missed.is_empty(),
        "described as returning content, still control class: {missed:?}"
    );
}

/// Actions that wait for something and so must be in the waiting pool with their long deadline;
/// the others that mention a timeout are reviewed exclusions (the timeout is a lifetime or a
/// setting, not how long the call blocks).
const NOT_WAITING: &[(&str, &str)] = &[
    (
        "handoff.live",
        "exclusive daemon cutover refuses new admissions while the terminal fence and successor handshake advance",
    ),
    (
        "request.create",
        "timeout is the request's lifetime; the call returns at once",
    ),
    (
        "tool.register",
        "timeout is the tool's run limit, applied when the tool runs",
    ),
    (
        "verify.configure",
        "stores a timeout; the call returns at once",
    ),
    (
        "agent.start",
        "structured negotiation and wait_ready take a waiting slot through request_waits",
    ),
    (
        "agent.task",
        "a new structured child negotiates in a waiting slot through request_waits. Turn delivery itself is asynchronous",
    ),
    (
        "agent.report",
        "`wait` is why the agent waits (a field of the report), not a blocking wait; the call returns at once",
    ),
    (
        "pane.report",
        "`wait` is why the agent waits (a field of the report), not a blocking wait; the call returns at once",
    ),
];

#[test]
fn every_action_that_can_block_on_a_timeout_is_a_waiting_method_or_a_reviewed_exclusion() {
    use seyal_protocol::limits::{WAITING_METHODS, is_waiting};
    let excluded: std::collections::HashSet<&str> = NOT_WAITING.iter().map(|(n, _)| *n).collect();
    let registry: std::collections::HashSet<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .map(|a| a.name)
        .collect();
    let mut missing = vec![];
    for a in seyal_core::runtime::ACTIONS.iter() {
        let mentions = a.params.contains("timeout_ms")
            || a.params.contains("wait_ms")
            || a.params.contains("wait?");
        if mentions && !is_waiting(a.name) && !excluded.contains(a.name) {
            missing.push(a.name);
        }
    }
    assert!(
        missing.is_empty(),
        "blocking actions held in the control pool: {missing:?}"
    );
    for n in WAITING_METHODS {
        // `agent.wait_regex` has a handler (agents_api.rs) but no registry entry.
        assert!(
            registry.contains(n) || *n == "agent.wait_regex",
            "WAITING_METHODS names {n}, which is not an action"
        );
    }
    for (n, _) in NOT_WAITING {
        assert!(registry.contains(n) && !is_waiting(n), "{n}");
    }
    // Unknown and plugin-registered methods default to the control pool.
    assert!(!is_waiting("plugin.some-tool.do_it"));
    assert!(!is_waiting("no.such.method"));
}

// ---- wait sites -----------------------------------------------------------------------------

/// Every source file that blocks on a wait (`pool::wait`, `recv_timeout`, `wait_timeout`, a child's
/// `wait`), with the actions it can hold a caller in. A new file with such a site fails the test
/// until someone lists it and says which actions block; each listed action must then be a waiting
/// method or a reviewed exclusion. Internal sites (a child reaped, a lifecycle join) list none.
// `agent.task_cancel` waits up to 5 s with a `thread::sleep` poll in agents/task.rs (plus 1.5 s for
// each `agent.cancel` it sends, which itself waits to see the agent stop), which no needle below
// matches; it is in WAITING_METHODS (the waiting pool) for that reason, so it is not listed here.
const WAIT_SITES: &[(&str, &[&str])] = &[
    // The browser actions wait inside the seyal-browser crate (a DevTools reply, the event feed);
    // browser.open, navigate, wait, events and pick are waiting methods for that reason.
    ("agents_api.rs", &["agent.prompt", "agent.cancel"]),
    // A bounded target-indexed subscription holds the Core wait action.
    ("agent_wait.rs", &["agent.wait"]),
    ("agents_api/wait.rs", &["agent.wait"]),
    // The prompt path split out of agents_api.rs: waits for the answer to settle (`pool::wait`).
    ("agents_api/prompt.rs", &["agent.prompt"]),
    // Test-only file (`#[cfg(test)]` at its declaration): coordinates a PTY tap with the test.
    ("agents_api/readiness_tests.rs", &[]),
    // Test-only ACP peers use bounded channels to coordinate simulated adapter messages.
    ("agents/acp/tests.rs", &[]),
    // ACP initialize and session/new negotiate in the launch wait slot. The turn and
    // permission exchange run off the connection thread. Only a waiting prompt may await it.
    (
        "agents/acp/mod.rs",
        &[
            "agent.start",
            "agent.task",
            "agent.prompt",
            "agent.close",
            "run.resume",
            "run.takeover",
        ],
    ),
    // Admission waits for the exact adapter generation. Turn events and permissions
    // run on the driver thread. Control-only zero-wait cancellation remains available.
    (
        "agents/acp/managed.rs",
        &[
            "agent.start",
            "agent.task",
            "agent.prompt",
            "agent.close",
            "run.resume",
            "run.takeover",
        ],
    ),
    ("agents/drivers.rs", &["agent.prompt", "agent.cancel"]),
    // The Teamwork-owned condition variable wakes agent.await after task publications.
    ("agents/team.rs", &["agent.await"]),
    // Test-only file: it waits for a restored pane's program.
    ("runtime/restore_no_shell_tests.rs", &[]),
    ("childenv.rs", &[]),
    // The supervisor process of a printed service unit waits for its daemon; no caller is held.
    ("service_managed.rs", &[]),
    // A start that finds the login-shell PATH lookup running waits for it, at most 10 s, once per
    // process (a condvar wait inside the program lookup). Any action that starts an agent can meet
    // it (agent.start, agent.task with `new`, pane.new); it is an accepted exception to the
    // waiting pool, bounded and rare, because the lookup happens once and is then cached.
    ("agent_path.rs", &[]),
    // A wait queued behind an earlier core.restrict waits (in 50 ms slices, cancellable) for that
    // routine request to finish before it takes its own connection.
    ("mcp.rs", &["agent.wait"]),
    // The bounded config scan (5 s): a read waits for it, no action is a waiting method for it.
    ("gitsafe/runner.rs", &[]),
    ("jobs.rs", &["job.wait"]),
    // A bounded (3 s) read of one process when a socket client connects; no action waits on it.
    ("pane_peer.rs", &[]),
    ("persistence/live.rs", &["handoff.live"]),
    ("pty_input.rs", &["handoff.live"]),
    ("events/notify.rs", &[]),
    // Reaps the child it just killed; never waits on anything else.
    ("power.rs", &[]),
    ("events/sched.rs", &["schedule.tick", "job.match"]),
    ("events/script.rs", &["script.invoke", "script.exec"]),
    ("work/tools.rs", &["tool.call"]),
    ("pool.rs", &[]),
    // The one runner of a bounded ssh, scp or git: it kills one that outlives its time limit.
    (
        "remote.rs",
        &[
            "host.exec",
            "remote.exec",
            "remote.read_file",
            "remote.write_file",
        ],
    ),
    // A directory plugin's own program: it is killed at its time limit, at a cancel or a reload.
    ("plugins/directory.rs", &[]),
    (
        "remote/conn.rs",
        &[
            "host.connect",
            "host.check",
            "host.exec",
            "host.api",
            "host.ports",
        ],
    ),
    ("requests.rs", &["request.wait"]),
    ("runtime/call.rs", &["session.wait"]),
    (
        "remote/exec_calls.rs",
        &["remote.exec", "remote.read_file", "remote.write_file"],
    ),
    ("runtime/lifecycle.rs", &[]),
    // Test-only file (`#[cfg(test)]` at its declaration): channels between its own threads.
    ("runtime/f19_state_tests.rs", &[]),
    ("runtime/edit_history/tests.rs", &[]),
    ("workflows/tests_pty.rs", &[]),
    // Test-only fixture coordinates the stalled launch and reaps its own outside peer.
    ("workflows/tests_p27.rs", &[]),
    // The lifecycle worker reaps step children after the run or resume action returns.
    ("workflows/execute.rs", &[]),
    // Test-only idle fixtures also wait for their own threads at publication boundaries.
    ("runtime/idle_tests.rs", &[]),
    ("runtime/mod.rs", &["events.poll"]),
    // Compiled only in tests, where it coordinates a rejected restore and shutdown.
    ("runtime/restore_no_shell_tests.rs", &[]),
    ("screen_sync.rs", &["screen.sync"]),
    // The retiring daemon waits on its replacement process; no action runs on it.
    ("managed_service.rs", &[]),
    // The managed-service supervisor waits on the daemon it keeps; no action runs on it.
    ("service_managed.rs", &[]),
    ("terminal/capture_calls.rs", &["session.run"]),
    // Plugin actions run an executable with a timeout: they are not registry actions, so they
    // take a control slot (docs/limits.md).
    ("session.rs", &[]),
    // The engine thread's loop, split out of session.rs: waits on its own queue with a timeout; no
    // action runs on it.
    ("session/engine_loop.rs", &[]),
    ("session/handoff.rs", &["handoff.live"]),
    // The cleanup thread polls rejected sessions on a short timeout; no action waits on it.
    ("session/rejected.rs", &[]),
    // Test-only file (`#[cfg(test)]` at its declaration): waits on its own sessions' threads.
    ("session/tests.rs", &[]),
    // The SSH recovery fixture reaps its own loopback sshd process under `session::tests`.
    ("session/tests/ssh_recovery.rs", &[]),
];

/// `text` without its `#[cfg(test)] mod ... { }` blocks (braces matched; good enough to tell
/// shipped code from test code in this tree).
fn without_test_modules(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("#[cfg(test)]\nmod ") {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        let Some(open) = after.find('{') else { break };
        let (mut depth, mut end) = (0usize, after.len());
        for (k, ch) in after[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + k + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn every_source_file_that_blocks_on_a_wait_is_reviewed_and_its_actions_are_waiting_methods() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    rust_files(&root, &mut files);
    let needles = [
        "pool::wait",
        "MAX_WAIT_MS",
        "recv_timeout",
        "wait_timeout",
        ".wait()",
        // It kills a child's group and waits for the child.
        "childenv::kill_group(",
    ];
    let mut found: Vec<String> = files
        .iter()
        .filter(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            // Shipped code only: a `#[cfg(test)] mod` may wait on its own threads.
            let shipped = without_test_modules(&text);
            needles.iter().any(|n| shipped.contains(n))
        })
        .map(|f| {
            f.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    found.sort();
    let listed: Vec<&str> = WAIT_SITES.iter().map(|(f, _)| *f).collect();
    let unreviewed: Vec<&String> = found
        .iter()
        .filter(|f| !listed.contains(&f.as_str()))
        .collect();
    assert!(
        unreviewed.is_empty(),
        "source files that block on a wait with no reviewed list of the actions they hold a caller in (add to WAIT_SITES): {unreviewed:?}"
    );
    let stale: Vec<&&str> = listed
        .iter()
        .filter(|f| !found.iter().any(|x| x == **f))
        .collect();
    assert!(
        stale.is_empty(),
        "WAIT_SITES lists files with no wait site any more: {stale:?}"
    );
    let excluded: std::collections::HashSet<&str> = NOT_WAITING.iter().map(|(n, _)| *n).collect();
    for (file, actions) in WAIT_SITES {
        for a in *actions {
            assert!(
                seyal_protocol::limits::is_waiting(a) || excluded.contains(a),
                "{file} can hold a caller in {a}, which is not a waiting method"
            );
        }
    }
}

// ---- measurement over a large state --------------------------------------------------------

/// Read actions that need something this test does not build (a remote host, a network, a
/// provider): their answers are small by shape and cannot be measured here.
const UNMEASURED: &[&str] = &[
    // Needs an installed browser; its reply is one path and a size.
    "browser.screenshot",
    // Need a remote host, a network or a provider.
    "host.status",
    "host.check",
    "host.ports",
    "update.check",
    "update.verify",
    "federation.arbitrate",
    "alert.tabs",
    // Need a record or credential this test does not create; each answers with one record.
    "core.auth",
    "agent.delegation",
    // Needs task records; its reply is bounded by construction (16 tasks, 2 KiB of result text
    // each) and measured at that worst case in tests/agent_orchestration.rs.
    "agent.await",
    "approval.status",
    "fan.status",
    "ship.merge_check",
    "receipt.get",
    "artifact.verify",
    "artifact.get",
    "plugin.info",
    "script.args",
    "repo.identity",
    "worktree.repositories",
    "view.validate",
    "copymode.state",
];

fn idv(v: &serde_json::Value) -> String {
    for k in [
        "id",
        "task",
        "request",
        "job",
        "work",
        "agent",
        "session",
        "tab",
        "workspace",
        "pane",
    ] {
        if let Some(s) = v[k].as_str() {
            return s.into();
        }
    }
    String::new()
}

/// Builds a large state (hundreds of tabs, agents, tasks, jobs, requests, a git repo with hundreds
/// of staged files, a full-block 400x120 screen), then calls every `FITS_CONTROL` action over the
/// socket. A wrong entry (an action whose answer grows with state) comes back `too_large` and
/// fails here: the classification is measured, not trusted.
#[test]
fn every_fits_control_action_stays_under_the_control_limit_on_a_large_state() {
    use seyal_client::Client;
    use seyal_protocol::limits::CONTROL_FRAME_BYTES;
    // The macOS lsof backend returns exit 1 when there are no TCP listeners.
    let _listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let rt = Runtime::with_state(Some(common::unique_dir("big-state").join("layout.json")));
    let sock = common::unique_socket("big-state");
    let (r, sk) = (rt.clone(), sock.clone());
    std::thread::spawn(move || seyal_core::server::serve_with(r, &sk, &[]).unwrap());
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let call = |m: &str, p: Value| rt.call(m, p);
    let ws = idv(&call("workspace.create", json!({"name": "big"})).unwrap());
    let mut tab0 = String::new();
    for i in 0..200 {
        let v = call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 900"], "name": format!("tab number {i} with a plausible longish title")}),
        )
        .unwrap();
        if i == 0 {
            tab0 = v["tab"].as_str().unwrap().into();
        }
    }
    // A full-block 400x120 shell with scrollback.
    let big = idv(&call(
        "session.create",
        json!({"argv": ["/bin/sh", "-i"], "cols": 400, "rows": 120}),
    )
    .unwrap());
    let ready = |m: &str| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !call("session.read", json!({"session": big})).unwrap()["text"]
            .as_str()
            .is_some_and(|t| t.contains(m))
        {
            assert!(std::time::Instant::now() < end, "waiting for {m}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    for part in seyal_protocol::limits::split_input("echo RDY_$((1+1))\n") {
        call("session.send_text", json!({"session": big, "text": part})).unwrap();
    }
    ready("RDY_2");
    let line = "\u{2588}".repeat(399);
    let cmd = format!(
        "i=0; while [ $i -lt 400 ]; do printf '%s https://example.com/p/%d /tmp/f_%d.rs:12\\n' '{line}' $i $i; i=$((i+1)); done; echo SB_$((2+2))\n"
    );
    for part in seyal_protocol::limits::split_input(&cmd) {
        call("session.send_text", json!({"session": big, "text": part})).unwrap();
    }
    ready("SB_4");
    // Agents, their queues, mail, threads, views.
    // Each agent starts in a deeply named repository, so its home and repository list (what
    // `agent.get`, `agent.list` and the activity count carry) are part of what is measured.
    let deep = common::unique_dir("big-state-agent-home")
        .join("a".repeat(120))
        .join("b".repeat(120));
    std::fs::create_dir_all(&deep).unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&deep)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let mut agents = vec![];
    for i in 0..55 {
        if call("agent.start", json!({"name": format!("agent{i}"), "argv": ["/bin/sh", "-c", "sleep 900"], "placement": "tab", "workspace": ws, "cwd": deep})).is_ok() {
            agents.push(format!("agent{i}"));
        }
    }
    let a0 = agents.first().cloned().unwrap_or_default();
    for a in agents.iter().skip(1).take(25) {
        let _ = call(
            "agent.report",
            json!({"agent": a, "state": "blocked", "message": "waiting on a human decision about the migration plan ".repeat(4)}),
        );
    }
    for i in 0..300 {
        let _ = call(
            "thread.append",
            json!({"agent": a0, "source": "observed", "role": if i % 2 == 0 {"prompt"} else {"reply"}, "text": format!("{i} {}", "conversation text of a plausible length; ".repeat(50))}),
        );
    }
    for i in 0..100 {
        let _ = call(
            "agent.queue_reply",
            json!({"agent": a0, "text": format!("{i} {}", "queued reply text ".repeat(100))}),
        );
    }
    for i in 0..100 {
        let _ = call(
            "agent.view_save",
            json!({"name": format!("view{i}"), "filter": {"kind": "custom", "label": format!("label {i}")}}),
        );
    }
    // Tasks, drafts, works, jobs, requests.
    let (mut task0, mut work0, mut job0) = (String::new(), String::new(), String::new());
    for i in 0..300 {
        if let Ok(v) = call(
            "task.create",
            json!({"title": format!("task {i}: a plausibly descriptive card title"), "prompt": "do the thing carefully ".repeat(40)}),
        ) && i == 0
        {
            task0 = idv(&v);
        }
        let _ = call(
            "task.draft_save",
            json!({"key": format!("d{i}"), "title": format!("draft {i}"), "prompt": "draft prompt text ".repeat(50)}),
        );
        if let Ok(v) = call(
            "work.create",
            json!({"objective": format!("objective {i} ").repeat(10), "owner": "me"}),
        ) && i == 0
        {
            work0 = idv(&v);
        }
    }
    for i in (0..200).rev() {
        let v = call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", if i == 0 {"head -c 600000 /dev/zero | tr '\\0' 'y' | fold -w 120"} else {"echo hi"}]}),
        );
        if i == 0
            && let Ok(v) = v
        {
            job0 = idv(&v);
        }
    }
    let _ = call("job.wait", json!({"job": job0, "timeout_ms": 60000}));
    let opts: Vec<String> = (0..200)
        .map(|i| format!("option {i} with a label of moderate length \u{65e5}\u{672c}"))
        .collect();
    for i in 0..300 {
        let _ = call(
            "request.create",
            json!({"kind": "multi", "title": format!("request {i}"), "detail": "detail ".repeat(100), "options": opts, "timeout_ms": 3_600_000}),
        );
    }
    // A repository with 400 staged and 400 untracked files.
    let repo = common::unique_dir("big-state-repo");
    let g = |a: &[&str]| {
        let o = std::process::Command::new("git")
            .args(a)
            .current_dir(&repo)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
    };
    g(&["init", "-q"]);
    g(&["commit", "-q", "--allow-empty", "-m", "i"]);
    for i in 0..400 {
        std::fs::write(
            repo.join(format!("some_directory_name_file_{i:04}.rs")),
            "fn changed_line() {}\n".repeat(25),
        )
        .unwrap();
    }
    g(&["add", "."]);
    for i in 0..400 {
        std::fs::write(
            repo.join(format!("untracked_with_a_long_name_{i:04}.txt")),
            "x",
        )
        .unwrap();
    }
    let rp = repo.canonicalize().unwrap().display().to_string();
    let _ = call("files.roots", json!({"set": [rp]}));
    let pane = call("layout.get", json!({}))
        .ok()
        .and_then(|l| {
            let s = l.to_string();
            s.find("\"pane\":\"")
                .map(|i| s[i + 8..].split('"').next().unwrap().to_string())
        })
        .unwrap_or_default();
    call(
        "pane.objective.set",
        json!({"pane":pane,"objective":"x".repeat(1024)}),
    )
    .unwrap();
    let allagents: Vec<Value> = agents.iter().map(|a| json!(a)).collect();
    let cases: Vec<(&str, Value)> = vec![
        ("core.info", json!({})),
        ("core.health", json!({})),
        ("core.hello", json!({"protocol": 1})),
        ("core.status", json!({})),
        ("session.selection", json!({"session": big})),
        (
            "session.hyperlink_at",
            json!({"session": big, "x": 0, "y": 0}),
        ),
        ("session.hints", json!({"session": big})),
        ("session.prompts", json!({"session": big})),
        ("session.link_at", json!({"session": big, "x": 10, "y": 5})),
        ("session.foreground", json!({"session": big})),
        (
            "layout.rects",
            json!({"tab": tab0, "cols": 400, "rows": 120}),
        ),
        ("agent.get", json!({"agent": a0})),
        ("agent.wait", json!({"agents": allagents, "timeout_ms": 0})),
        ("agent.close_impact", json!({"workspace": ws})),
        ("agent.handovers", json!({})),
        ("agent.describe", json!({"agent": a0})),
        ("agent.blocked", json!({"agent": a0})),
        ("agent.approvals", json!({"limit": 16})),
        ("agent.explain", json!({"agent": a0})),
        ("agent.discover", json!({"agent": a0})),
        ("agent.auto_detect", json!({})),
        ("agent.presets", json!({})),
        ("agent.delegation", json!({"task": task0})),
        ("agent.children", json!({"agent": a0})),
        ("agent.inbox", json!({})),
        ("pane.objective.get", json!({"pane": pane})),
        ("task.draft_get", json!({"key": "d0"})),
        ("task.get", json!({"id": task0})),
        ("task.next", json!({})),
        ("approval.status", json!({})),
        ("job.get", json!({"job": job0})),
        ("job.wait", json!({"job": job0, "timeout_ms": 0})),
        ("fan.status", json!({})),
        ("ship.merge_check", json!({"repo": rp, "branch": "main"})),
        ("settings.get", json!({"key": "term.paste_warning"})),
        ("edit.history", json!({})),
        ("font.resolve", json!({})),
        ("work.get", json!({"id": work0})),
        ("receipt.get", json!({"id": "none"})),
        ("artifact.verify", json!({"id": "none"})),
        ("artifact.get", json!({"id": "none"})),
        ("verify.get", json!({})),
        ("state.info", json!({})),
        ("restore.summary", json!({})),
        ("keys.doctor", json!({})),
        ("keys.mode", json!({"mode": "pane"})),
        ("keys.conflicts", json!({})),
        ("theme.resolve", json!({})),
        ("link.validate", json!({"url": "https://example.com"})),
        ("port.discover", json!({})),
        ("actions.describe", json!({"action": "agent.start"})),
        ("target.resolve", json!({"target": big})),
        ("config.path", json!({})),
        ("config.issues", json!({})),
        ("config.defaults", json!({})),
        ("config.origin", json!({"key": "term.paste_warning"})),
        ("copymode.state", json!({"session": big})),
        ("plugin.info", json!({"name": "none"})),
        ("plugin.resolve_link", json!({"url": "https://example.com"})),
        ("script.args", json!({"name": "none"})),
        ("integration.inventory", json!({})),
        ("integration.hook_snippet", json!({"kind": "claude"})),
        ("adapter.get", json!({"agent": a0})),
        ("thread.recap", json!({"agent": a0})),
        ("context.get", json!({"agent": a0})),
        ("gate.status", json!({"dir": rp})),
        ("files.select", json!({"path": rp})),
        ("repo.identity", json!({"dir": rp})),
        ("dispatch.status", json!({})),
        ("publish.status", json!({"dir": rp})),
        ("isolation.capabilities", json!({})),
        ("resource.host", json!({})),
        ("power.report", json!({})),
        ("packs.list", json!({})),
        ("policy.status", json!({})),
        ("palette.scopes", json!({})),
        ("usage.summary", json!({})),
        ("usage.export", json!({})),
        ("usage.budget.get", json!({})),
        ("usage.budget.check", json!({})),
        ("power.status", json!({})),
        ("skill.topics", json!({})),
        ("compat.verbs", json!({"shim": "compat-mux"})),
        ("server.modes", json!({})),
        ("view.kinds", json!({})),
        ("view.validate", json!({"kind": "json", "text": "{}"})),
        ("alert.config", json!({})),
        ("capability.get", json!({"name": "screen.sync"})),
        ("git.status", json!({"path": rp})),
        ("tab.get", json!({"tab": tab0})),
        ("pane.split_preview", json!({"pane": pane})),
        ("pane.neighbors", json!({"pane": pane})),
        ("kube.pane_context", json!({"pane": pane})),
        ("sidebar.rows", json!({})),
        ("activity.state", json!({})),
        ("activity.state", json!({"processes": true})),
        // Last: it narrows this connection to nothing.
        ("core.restrict", json!({})),
    ];
    let fits: std::collections::HashSet<&str> = FITS_CONTROL.iter().copied().collect();
    let mut measured: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut refused = std::collections::BTreeMap::new();
    let (mut largest, mut worst) = (0usize, "");
    for (m, p) in &cases {
        if !fits.contains(m) {
            continue;
        }
        match c.call_checked(m, p.clone()) {
            Ok(Ok(v)) => {
                let n = size(&json!({"id": 1, "ok": true, "result": v}));
                assert!(
                    n <= CONTROL_FRAME_BYTES,
                    "{m} is {n} bytes on the large state: it is not a control-class reply"
                );
                if n > largest {
                    (largest, worst) = (n, m);
                }
                measured.insert(m);
            }
            Ok(Err(e)) => {
                assert_ne!(e.code, "too_large", "{m}: {e}");
                refused.insert(m, e.to_string());
            }
            Err(e) => panic!("{m}: {e}"),
        }
    }
    println!(
        "large state: {} FITS_CONTROL actions measured, largest {worst} at {largest} bytes",
        measured.len()
    );
    let unmeasured: Vec<(&str, Option<&String>)> = FITS_CONTROL
        .iter()
        .filter(|n| !measured.contains(*n) && !UNMEASURED.contains(n))
        .map(|n| (*n, refused.get(n)))
        .collect();
    assert!(
        unmeasured.is_empty(),
        "FITS_CONTROL actions this test never measured with a successful call (fix their parameters or review them into UNMEASURED): {unmeasured:?}"
    );
}
