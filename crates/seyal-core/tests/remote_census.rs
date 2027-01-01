//! CONN-001 (#446) census: every place that builds an ssh run or a remote command is listed in
//! `seyal_core::remote::census::REMOTE_COMMANDS`, and the docs carry that table word for word.
//!
//! Core: each hit of a builder token (`TOKENS`) outside test modules and `fn` signatures must
//! carry a `// census: <action>[, <action>]` marker on its line or within `NEAR` lines above,
//! naming listed actions (or `helper`, for a shared runner whose callers carry the action), and
//! every listed action must be named by some marker. Term never builds ssh commands: it calls
//! Core actions, so its literal calls of listed actions are counted per file below, each with
//! what triggers it. A guard, not a proof: see the census module's own note.
mod common;

use std::path::{Path, PathBuf};

use seyal_core::remote::census;

/// Tokens that start an ssh run or build a remote command string in Core.
const TOKENS: &[&str] = &[
    "ssh::program()",
    "ssh_program()",
    "host_run(",
    "transport(",
    "t.run(",
    "pane_argv(",
    "session_argv(",
    "remote::exec(",
    "remote::read_file(",
    "remote::write_file_run(",
    "command(program())",
];

/// Tokens that build a remote `seyalctl` command; only searched under `src/remote` (elsewhere
/// `seyalctl` names the local CLI in help and usage text).
const REMOTE_TOKENS: &[&str] = &["\"seyalctl ", "format!(\"seyalctl"];

/// How far above a token its marker may be.
const NEAR: usize = 5;

/// Term's calls of census actions: (file under crates/seyal-term/src, action, count, trigger).
/// Every one is an explicit person's action except `host.status`, which runs no remote command.
const TERM_CALLS: &[(&str, &str, usize, &str)] = &[
    (
        "form_build.rs",
        "forward.open",
        1,
        "a saved rule asks for no direction or ports in the forward form (calls nothing itself)",
    ),
    (
        "form.rs",
        "forward.open",
        1,
        "checks the fields of a submitted forward form (calls nothing itself)",
    ),
    (
        "palette_here.rs",
        "forward.open",
        2,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "palette_here.rs",
        "host.check",
        1,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "palette_here.rs",
        "host.connect",
        1,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "palette_here.rs",
        "host.copy_from",
        1,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "palette_here.rs",
        "host.copy_to",
        1,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "palette_here.rs",
        "host.disconnect",
        1,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "palette_here.rs",
        "host.import_ssh_config",
        1,
        "a palette row of this place: it runs only when the person chooses it, calls nothing itself",
    ),
    (
        "app/commands.rs",
        "host.copy_from",
        1,
        "routes a submitted Download form to the transfer runner (calls nothing itself)",
    ),
    (
        "app/commands.rs",
        "host.copy_to",
        1,
        "routes a submitted copy form to the transfer runner (calls nothing itself)",
    ),
    (
        "app/palette_input.rs",
        "remote.open_session",
        1,
        "Open Session pressed in the palette: opens Quick Connect, calls nothing",
    ),
    (
        "app/palette_pick.rs",
        "remote.open_session",
        1,
        "palette row list: the row opens Quick Connect and calls nothing",
    ),
    (
        "app/snapshot_cli.rs",
        "remote.open_session",
        1,
        "the scene runner's own step (a screenshot fixture, never at runtime)",
    ),
    (
        "backend.rs",
        "forward.close",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "forward.open",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "host.check",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "host.connect",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "host.export_ssh_config",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "host.import_ssh_config",
        2,
        "selects the action's worker connection and the read queue for names-only requests (calls nothing)",
    ),
    (
        "backend.rs",
        "host.install_key",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "host.known_hosts_path",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "host.status",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "backend.rs",
        "remote.reopen_session",
        2,
        "names the actions that get their own connection and queue (calls nothing)",
    ),
    (
        "backend.rs",
        "sshkey.list",
        1,
        "names the actions that get their own connection (calls nothing)",
    ),
    (
        "connections.rs",
        "host.status",
        1,
        "a focus change to a pane on a saved, connected host: local `ssh -O check`, no remote command",
    ),
    (
        "connections_activity.rs",
        "forward.close",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "forward.open",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "host.check",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "host.copy_from",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "host.copy_to",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "host.install_key",
        2,
        "classifies key-install outcomes and names the recorded action on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "host.ports",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "remote.open_session",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "remote.open_typed",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "remote.reopen_session",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "connections_activity.rs",
        "remote.session",
        1,
        "names a recorded action to word it on the Activity page (calls nothing)",
    ),
    (
        "cx/chip_menu.rs",
        "host.copy_to",
        2,
        "Upload File… in a host chip menu where there is no file chooser: opens the copy form; nothing is copied until it is submitted",
    ),
    (
        "cx/chip_menu.rs",
        "remote.open_session",
        1,
        "New Pane Here pressed in a saved host's chip menu",
    ),
    (
        "cx/chip_menu.rs",
        "remote.open_typed",
        1,
        "New Pane Here pressed in a typed host's chip menu",
    ),
    (
        "cx/config_pages.rs",
        "host.import_ssh_config",
        1,
        "reads the SSH config in pages, a dry run only, when the import page or an imported host's panel is opened by a press, or for the view's unsaved count: local `ssh -G`, no connection",
    ),
    (
        "cx/import.rs",
        "host.export_ssh_config",
        1,
        "Export as SSH Config pressed: the text is asked for and shown; `ssh -G` only, no connection",
    ),
    (
        "cx/import.rs",
        "host.import_ssh_config",
        1,
        "the import page opened by a press (a dry run), and Save pressed on it: local `ssh -G` only, no connection",
    ),
    (
        "cx/install_key.rs",
        "host.install_key",
        1,
        "Install Key pressed: the preview runs nothing on a host; Run in a Pane pressed opens the pane",
    ),
    (
        "cx/pages.rs",
        "host.connect",
        2,
        "a switch pressed on a host that is not connected, and the answer's handling",
    ),
    (
        "cx/pages.rs",
        "host.status",
        1,
        "handling the answer to the checks of pages_wait.rs (calls nothing)",
    ),
    (
        "cx/pages.rs",
        "token.revoke",
        2,
        "handling the answer and saying which panes were kept (calls nothing)",
    ),
    (
        "cx/pages_read.rs",
        "sshkey.list",
        1,
        "Show Hosts Using These Keys pressed on the SSH Keys page: `ssh -G` per saved host, no connection",
    ),
    (
        "cx/pages_open.rs",
        "forward.close",
        1,
        "an open forward's switch pressed",
    ),
    (
        "cx/pages_open.rs",
        "forward.open",
        1,
        "a forward's switch pressed, or Save and Turn On; and the open after that sign-in, once the host shows as up",
    ),
    (
        "cx/pages_open.rs",
        "host.connect",
        3,
        "a switch pressed on a host that is not connected: asked once, its guard released by the answer",
    ),
    (
        "cx/pages_stop.rs",
        "token.revoke",
        1,
        "Stop Access pressed, then the confirmation card's own button",
    ),
    (
        "cx/pages_wait.rs",
        "host.status",
        1,
        "after a person's sign-in that does not show as up yet: at most three checks of the local control socket",
    ),
    (
        "cx/panel.rs",
        "host.check",
        1,
        "the list of row actions that run on a host, which save its edits first (no call)",
    ),
    (
        "cx/panel.rs",
        "host.copy_from",
        1,
        "the list of row actions that run on a host, which save its edits first (no call)",
    ),
    (
        "cx/panel.rs",
        "host.copy_to",
        2,
        "Upload pressed on a host with an open pane (its form opens, nothing is copied until submitted); and the list of row actions that save edits first (no call)",
    ),
    (
        "cx/panel.rs",
        "remote.open_session",
        1,
        "the list of row actions that run on a host, which save its edits first (no call)",
    ),
    (
        "cx/panel.rs",
        "host.import_ssh_config",
        1,
        "a host that follows the SSH config is shown: a dry run with local `ssh -G`, no connection",
    ),
    (
        "cx/panel_menu.rs",
        "host.check",
        1,
        "Core's row of a host menu matched to its place (no call)",
    ),
    (
        "cx/panel_menu.rs",
        "host.copy_from",
        1,
        "Core's row of a host menu matched to its place (no call)",
    ),
    (
        "cx/panel_menu.rs",
        "host.copy_to",
        1,
        "Core's row of a host menu matched to its place (no call)",
    ),
    (
        "cx/panel_menu.rs",
        "host.install_key",
        1,
        "Core's row of a host menu matched to its place (no call)",
    ),
    (
        "cx/panel_menu.rs",
        "remote.open_session",
        2,
        "Core's rows of a host menu matched to their places; pressing one opens through cx/view.rs",
    ),
    (
        "cx/mod.rs",
        "host.connect",
        1,
        "handling the `cancelled` answer of a connect the person stopped (calls nothing)",
    ),
    (
        "cx/mod.rs",
        "host.known_hosts_path",
        1,
        "the names a service older than the window may lack, to word its refusal (no call)",
    ),
    (
        "cx/mod.rs",
        "remote.open_typed",
        1,
        "the names a service older than the window may lack, to word its refusal (no call)",
    ),
    (
        "cx/mod.rs",
        "remote.reopen_session",
        1,
        "the names a service older than the window may lack, to word its refusal (no call)",
    ),
    (
        "cx/mod.rs",
        "host.status",
        1,
        "Quick Connect or the Connections view opened: local `ssh -O check` on hosts that look connected; no remote command and no new connection",
    ),
    (
        "cx/queued.rs",
        "host.connect",
        2,
        "runs a queued connect the person asked for, unless Cancel was pressed first",
    ),
    (
        "cx/queued.rs",
        "host.disconnect",
        2,
        "Cancel pressed on a connect, queued or just up",
    ),
    (
        "cx/quick.rs",
        "host.import_ssh_config",
        1,
        "Quick Connect or a scope pill opened with no saved host, or typing in the card or under an SSH pill (at most once in five minutes): a dry run that lists config aliases, local `ssh -G` only, contacts no host; nothing is saved",
    ),
    (
        "cx/quick_act.rs",
        "host.disconnect",
        1,
        "Cancel pressed on a host that is signing in, in Quick Connect",
    ),
    (
        "cx/quick_act.rs",
        "remote.open_session",
        1,
        "Return, Cmd/Ctrl+Return, Alt+Return or a click on a saved host in Quick Connect or under a scope pill of the palette, or Retry on a host whose pane is gone",
    ),
    (
        "cx/quick_act.rs",
        "remote.open_typed",
        1,
        "Return or a click on a typed address, a pasted ssh line, a remembered host or an SSH config host in Quick Connect or the palette",
    ),
    (
        "cx/quick_act.rs",
        "remote.reopen_session",
        1,
        "Retry pressed on an ended host in Quick Connect whose pane is still there",
    ),
    (
        "cx/recovery.rs",
        "host.known_hosts_path",
        2,
        "Copy Known Hosts Path pressed on a recovery card, and its answer: local `ssh -G`, no connection",
    ),
    (
        "cx/recovery.rs",
        "remote.reopen_session",
        4,
        "Retry or Reconnect pressed (or Return in the focused ended pane) on a recovery card, and its answer",
    ),
    (
        "cx/recovery.rs",
        "sshkey.list",
        2,
        "Copy Public Key pressed on a recovery card for a host with no set key, and its answer: local tools only",
    ),
    (
        "cx/scopes.rs",
        "host.check",
        1,
        "picks the line icon of a host action row (calls nothing)",
    ),
    (
        "cx/scopes.rs",
        "host.copy_from",
        1,
        "picks the line icon of a host action row (calls nothing)",
    ),
    (
        "cx/scopes.rs",
        "host.copy_to",
        1,
        "picks the line icon of a host action row (calls nothing)",
    ),
    (
        "cx/scopes.rs",
        "host.disconnect",
        1,
        "names the action so its menu entry shows only while a connection is up (calls nothing)",
    ),
    (
        "cx/scopes.rs",
        "host.install_key",
        1,
        "picks the line icon of a host action row (calls nothing)",
    ),
    (
        "cx/scopes.rs",
        "remote.open_session",
        2,
        "picks the line icon of a host action row (calls nothing)",
    ),
    (
        "cx/scopes_flow.rs",
        "forward.close",
        1,
        "Return or a click on an open saved forward under the Forward pill",
    ),
    (
        "cx/scopes_flow.rs",
        "forward.open",
        1,
        "Return or a click on a closed saved forward under the Forward pill",
    ),
    (
        "cx/scopes_flow.rs",
        "host.import_ssh_config",
        1,
        "handling the answer to the dry run (calls nothing)",
    ),
    (
        "cx/scopes_flow.rs",
        "sshkey.list",
        2,
        "SSH Keys\u{2026} pressed under the SSH pill shows the Keys page; the other names the row (calls nothing)",
    ),
    (
        "cx/test_card.rs",
        "host.check",
        1,
        "Test Connection pressed: one run for that press",
    ),
    (
        "cx/view.rs",
        "host.import_ssh_config",
        1,
        "the Connections view's menu opened: a dry run that counts unsaved aliases with local `ssh -G`, no connection",
    ),
    (
        "cx/view.rs",
        "remote.open_session",
        1,
        "Enter pressed on a saved host in the Connections view",
    ),
    (
        "cx/view.rs",
        "remote.open_typed",
        1,
        "Enter pressed on a typed host of the Connections view's Recent page",
    ),
    (
        "cx/view.rs",
        "sshkey.list",
        1,
        "names the key list action and dispatches its reply by request owner (calls nothing)",
    ),
    (
        "cx/view_data.rs",
        "sshkey.list",
        1,
        "the SSH Keys page entered, a Key list or New Host opened, or Install Key pressed: local key tools without `ssh -G` or a connection",
    ),
    (
        "cx/view_menus.rs",
        "host.export_ssh_config",
        1,
        "the form of Export as SSH Config in the view's menu: writes a local file, contacts nothing",
    ),
    (
        "cx/view_menus.rs",
        "remote.open_session",
        1,
        "a pane opened from the view's row menu closes the view (calls nothing)",
    ),
    (
        "cx/view_menus.rs",
        "remote.open_typed",
        1,
        "the same for a typed host (calls nothing)",
    ),
    (
        "recently_closed/mod.rs",
        "closed.reopen",
        1,
        "Return or click on a closed item or the reopen-last shortcut; a person confirms reconnecting any ended saved host",
    ),
    (
        "transfer.rs",
        "host.copy_from",
        4,
        "a Download form the person submitted (palette or pane menu): never implicit; one more names the action in a download failure",
    ),
    (
        "transfer.rs",
        "host.copy_to",
        5,
        "Upload pressed on the drop card (one call per file), or a copy form the person submitted: never implicit; one more names the action in an upload failure",
    ),
];

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The lines of a source file that count: up to its first inline test module (`mod x {`). A
/// declaration of a test module in its own file (`mod x_tests;`) does not end the scan.
fn live_lines(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .windows(2)
        .position(|w| w[0].trim() == "#[cfg(test)]" && w[1].contains("mod ") && w[1].contains('{'))
        .unwrap_or(lines.len());
    lines[..end].to_vec()
}

/// A function signature line (its own name may contain a token, as in `fn transport(`).
fn is_signature(code: &str) -> bool {
    let code = code
        .trim_start_matches("pub(crate) ")
        .trim_start_matches("pub(super) ")
        .trim_start_matches("pub ");
    code.starts_with("fn ")
}

/// Core files that name remote actions as literals, outside the files that dispatch them
/// (`remote/calls.rs`, `runtime/call.rs`), the census itself and the record of remote activity
/// (`remote/audit.rs`, which only describes calls): (file, count, why). A file that
/// calls one of them for another action is listed in `census::DELEGATES`; the rest name them as
/// registry data. A new literal fails until it is listed here.
const CORE_LITERALS: &[(&str, usize, &str)] = &[
    (
        "src/access.rs",
        23,
        "target and scope tables, and the forward's own host (HNC-08)",
    ),
    (
        "src/agents/extension_actions.rs",
        2,
        "delegates: agent.list/agent.get with host_id",
    ),
    (
        "src/approvals.rs",
        2,
        "single-use approval for the exact closed item; the names whose approval survives a refusal for size",
    ),
    (
        "src/grant_work.rs",
        2,
        "delegates: a grant ending closes its forwards and connections",
    ),
    ("src/integrations.rs", 2, "grant profile data"),
    (
        "src/packs/remote.rs",
        4,
        "delegates: the pack hands the four command actions to remote_call",
    ),
    (
        "src/policy.rs",
        5,
        "dispatch rule for remote.open_session, remote.open_typed and remote.reopen_session",
    ),
    (
        "src/policy_retry.rs",
        50,
        "idempotency and cancellation tables",
    ),
    ("src/policy_table.rs", 44, "effect and sensitivity tables"),
    ("src/presentation.rs", 1, "action description"),
    ("src/profiles.rs", 6, "grant profile data"),
    (
        "src/remote/environments.rs",
        6,
        "protected-target gate lists (refuse or ask; nothing is sent)",
    ),
    (
        "src/remote/forwards.rs",
        2,
        "the remote activity line that names the action",
    ),
    (
        "src/remote/grant_reach.rs",
        14,
        "names the actions each word of what a grant reaches stands for (calls nothing)",
    ),
    (
        "src/remote/grants.rs",
        1,
        "delegate: telling a host that a grant ended",
    ),
    (
        "src/remote/host_calls.rs",
        1,
        "the remote activity line that names the action",
    ),
    (
        "src/remote/modes.rs",
        3,
        "delegates: remote.open_url, remote.fetch_open, compose.call",
    ),
    ("src/remote/specs.rs", 21, "action specs"),
    (
        "src/remote/sshkeys.rs",
        1,
        "sshkey.list dispatch (its ssh -G runs carry the census marker)",
    ),
    (
        "src/runtime/closed_items.rs",
        2,
        "availability and approval checks",
    ),
    ("src/runtime/closed_restore.rs", 2, "layout events"),
    (
        "src/runtime/edit_history/layout.rs",
        1,
        "delegates: undo of a close",
    ),
    ("src/runtime/sessions.rs", 2, "event payloads"),
    ("src/runtime/specs/layout.rs", 1, "action spec"),
    ("src/runtime/specs/tools.rs", 4, "action specs"),
    (
        "src/untargeted.rs",
        5,
        "untargeted action list (`forward.close` is targeted by its forward's host, HNC-08)",
    ),
    ("src/work/flow.rs", 1, "delegates: files.* with host_id"),
    (
        "src/work_review.rs",
        3,
        "delegates: inbox.list/dismiss/snooze/restore",
    ),
    (
        "src/workflows/tests_p27.rs",
        1,
        "compiled only in tests: token.revoke during a stalled workflow step",
    ),
];

fn is_test_file(p: &Path) -> bool {
    let name = p.file_name().unwrap().to_string_lossy();
    name.ends_with("_tests.rs")
        || name == "tests.rs"
        || p.components().any(|c| c.as_os_str() == "tests")
}

fn markers(line: &str) -> Option<Vec<String>> {
    let (_, rest) = line.split_once("// census:")?;
    let list = rest.split('(').next().unwrap_or("");
    Some(
        list.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

#[test]
fn every_core_remote_command_site_is_listed() {
    let listed = census::actions();
    let mut files = Vec::new();
    rust_files(&crate_dir().join("src"), &mut files);
    files.sort();
    let mut unmarked = Vec::new();
    let mut unknown = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for f in &files {
        if is_test_file(f) {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let lines = live_lines(&text);
        let rel = f.strip_prefix(crate_dir()).unwrap().display().to_string();
        if rel == "src/remote/audit.rs" {
            // The record of remote activity describes the command of a call that already ran: it
            // may build the same strings, but it must start nothing.
            for (n, l) in lines.iter().enumerate() {
                for t in [
                    "Command::new(",
                    ".spawn(",
                    ".output(",
                    "host_run(",
                    "transport(",
                    "t.run(",
                    "remote::exec(",
                    "write_file_run(",
                ] {
                    if l.contains(t) {
                        unmarked.push(format!("{rel}:{}: starts a process: {}", n + 1, l.trim()));
                    }
                }
            }
            continue;
        }
        if rel == "src/remote/census.rs" {
            continue; // the table itself
        }
        let remote = rel.starts_with("src/remote");
        for (i, line) in lines.iter().enumerate() {
            if let Some(names) = markers(line) {
                for n in names {
                    if n != "helper" && !listed.contains(&n.as_str()) {
                        unknown.push(format!("{rel}:{}: {n}", i + 1));
                    }
                    used.push(n);
                }
            }
            let code = line.trim_start();
            if code.contains("command(\"ssh\"") || code.contains("Command::new(\"ssh\"") {
                unmarked.push(format!(
                    "{rel}:{}: starts ssh by name; use ssh::program()",
                    i + 1
                ));
            }
            if code.starts_with("//") || is_signature(code) {
                continue;
            }
            let hit = TOKENS.iter().any(|t| line.contains(t))
                || remote && REMOTE_TOKENS.iter().any(|t| line.contains(t));
            if !hit {
                continue;
            }
            let from = i.saturating_sub(NEAR);
            if !lines[from..=i].iter().any(|l| markers(l).is_some()) {
                unmarked.push(format!("{rel}:{}: {}", i + 1, code));
            }
        }
    }
    assert!(
        unmarked.is_empty(),
        "remote command sites without a `// census: <action>` marker (list the command in remote/census.rs and the docs):\n{}",
        unmarked.join("\n")
    );
    assert!(
        unknown.is_empty(),
        "census markers that name actions missing from REMOTE_COMMANDS:\n{}",
        unknown.join("\n")
    );
    let stale: Vec<&&str> = listed
        .iter()
        .filter(|a| !used.iter().any(|u| u == *a))
        .collect();
    assert!(
        stale.is_empty(),
        "REMOTE_COMMANDS rows that no code site names: {stale:?}"
    );
}

#[test]
fn core_literals_of_remote_actions_are_counted() {
    let mut files = Vec::new();
    rust_files(&crate_dir().join("src"), &mut files);
    files.sort();
    let mut got: Vec<(String, usize)> = Vec::new();
    for f in &files {
        if is_test_file(f) {
            continue;
        }
        let rel = f.strip_prefix(crate_dir()).unwrap().display().to_string();
        if matches!(
            rel.as_str(),
            "src/remote/calls.rs"
                | "src/runtime/call.rs"
                | "src/remote/census.rs"
                | "src/remote/audit.rs"
                | "src/remote/exec_calls.rs"
        ) {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let lines = live_lines(&text);
        let n: usize = census::actions()
            .iter()
            .map(|a| {
                let lit = format!("\"{a}\"");
                lines.iter().map(|l| l.matches(&lit).count()).sum::<usize>()
            })
            .sum();
        if n > 0 {
            got.push((rel, n));
        }
    }
    let want: Vec<(String, usize)> = CORE_LITERALS
        .iter()
        .map(|(f, n, _)| (f.to_string(), *n))
        .collect();
    assert_eq!(
        got, want,
        "Core files naming remote actions changed: a call into one for another action is a delegate (add it to census::DELEGATES and the docs); then update CORE_LITERALS"
    );
}

#[test]
fn term_calls_of_remote_actions_are_counted() {
    let src = crate_dir().join("../seyal-term/src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    files.sort();
    let mut found: Vec<(String, String, usize)> = Vec::new();
    let mut spawns = Vec::new();
    for f in &files {
        if is_test_file(f) {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let lines = live_lines(&text);
        let rel = f.strip_prefix(&src).unwrap().display().to_string();
        for a in census::actions() {
            let lit = format!("\"{a}\"");
            let n = lines.iter().filter(|l| l.contains(&lit)).count();
            if n > 0 {
                found.push((rel.clone(), a.to_string(), n));
            }
        }
        for (i, l) in lines.iter().enumerate() {
            if l.contains("command(\"ssh\"") || l.contains("Command::new(\"ssh\"") {
                spawns.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    assert!(
        spawns.is_empty(),
        "Term must not spawn ssh itself; call a Core action: {spawns:?}"
    );
    let want: Vec<(String, String, usize)> = TERM_CALLS
        .iter()
        .map(|(f, a, n, _)| (f.to_string(), a.to_string(), *n))
        .collect();
    let mut got = found.clone();
    got.sort();
    let mut want_sorted = want.clone();
    want_sorted.sort();
    assert_eq!(
        got, want_sorted,
        "Term calls of remote-touching actions changed: list each with its trigger in TERM_CALLS (an implicit trigger must not run a remote command)"
    );
}

/// The rows between `<!-- remote-commands:begin -->` and `<!-- remote-commands:end -->`.
fn doc_table(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    let (_, rest) = text
        .split_once("<!-- remote-commands:begin -->")
        .unwrap_or_else(|| panic!("{} has no remote-commands table", path.display()));
    let (body, _) = rest.split_once("<!-- remote-commands:end -->").unwrap();
    body.trim()
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect()
}

#[test]
fn docs_tables_match_the_census() {
    let want = census::markdown();
    for doc in [
        "../../docs/runtime.md",
        "../../website/src/content/docs/configure/security.md",
    ] {
        let path = crate_dir().join(doc);
        assert_eq!(
            doc_table(&path),
            want,
            "{doc}: the remote-commands table differs from remote/census.rs; replace it with:\n{}",
            want.join("\n")
        );
    }
}
