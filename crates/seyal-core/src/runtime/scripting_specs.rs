//! The action specs this module registers.

use crate::runtime::ActionSpec;

const fn spec(
    name: &'static str,
    description: &'static str,
    scope: &'static str,
    params: &'static str,
) -> ActionSpec {
    ActionSpec {
        name,
        description,
        scope,
        params,
    }
}

pub const SPECS: &[ActionSpec] = &[
    spec(
        "help",
        "Describe one action (scope, params, example) or list all; same data as `seyalctl help <action> [--json]`",
        "read",
        "{action?}",
    ),
    spec(
        "actions.describe",
        "Describe one registered action with its scope, parameters and CLI example",
        "read",
        "{action}",
    ),
    spec(
        "api.schema",
        "Machine-readable API schema: every method with typed inputs, scope, target declaration, error codes and a revision that changes when any contract changes",
        "read",
        "{action?}",
    ),
    spec(
        "core.status",
        "Daemon status: version, protocol, pid, uptime, sessions",
        "read",
        "{}",
    ),
    spec(
        "core.shutdown",
        "Stop the daemon cleanly (only when running under seyald)",
        "approve",
        "{}",
    ),
    spec(
        "target.resolve",
        "Resolve an explicit target (session id, pane id, agent name or exact pane title); ambiguous names are an error",
        "read",
        "{target}",
    ),
    spec(
        "config.validate",
        "Validate config text or a file; line and field errors, nothing applied",
        "read",
        "{text?|path?}",
    ),
    spec(
        "config.reload",
        "Reload configuration: apply the config file (a bad entry is reported and skipped; a syntax error keeps the last good settings)",
        "control",
        "{path?}",
    ),
    spec(
        "config.init",
        "Write the documented starter config file; never overwrites an existing one",
        "control",
        "{path?}",
    ),
    spec(
        "config.check",
        "List every problem in the config file (line, field, message); nothing is applied",
        "read",
        "{text?|path?}",
    ),
    spec(
        "config.print",
        "The settings in effect with where each came from (default, config file line, runtime), and the key bindings the file set",
        "read",
        "{changed?}",
    ),
    spec(
        "config.path",
        "Where the config file is ($SEYAL_CONFIG, else $XDG_CONFIG_HOME or ~/.config + the channel directory and config.toml) and whether it exists",
        "read",
        "{path?}",
    ),
    spec(
        "config.issues",
        "Problems and held changes from the latest config reload. A held change includes a request ID in request only while the request is open",
        "read",
        "{}",
    ),
    spec(
        "config.reload_if_changed",
        "Reload the config file only when its mtime, size or inode changed since the last check; a bad file keeps the last good settings. seyald polls this",
        "control",
        "{path?}",
    ),
    spec(
        "hooks.install",
        "Add Seyal's state-report hooks to an agent kind's own settings file, the one the hooks profile of its manifest entry names (agent: an agent kind name, built in or loaded with agent.manifest_load). Without confirm:true it only shows the diff; backs up on first edit; idempotent",
        "admin",
        "{agent, confirm?}",
    ),
    spec(
        "hooks.uninstall",
        "Remove only Seyal's report hooks from an agent kind's settings file (agent: an agent kind name). Without confirm:true it only shows the diff",
        "admin",
        "{agent, confirm?}",
    ),
    spec(
        "config.defaults",
        "The default config as a valid config file",
        "read",
        "{}",
    ),
    spec(
        "config.origin",
        "Where a setting's value came from: default, config file line, or settings.set",
        "read",
        "{key}",
    ),
    spec(
        "session.run",
        "Submit one command line (appends Enter) and wait for completion: shell-integration mark when available, else output quiet. Not a raw send",
        "input",
        "{session, command, timeout_ms?=30000, quiet_ms?=600}",
    ),
    spec(
        "session.clear",
        "Clear the visible screen (and scrollback with scrollback:true+confirm:true) without touching the program",
        "control",
        "{session, scrollback?, confirm?}",
    ),
    spec(
        "session.reset",
        "Reset the terminal emulator state (not the program); needs confirm:true",
        "control",
        "{session, confirm?}",
    ),
    spec(
        "pane.capture",
        "Capture the visible pane as plain, ansi, html (escaped), svg or png (base64); size-capped",
        "read",
        "{session, format?='plain'|'ansi'|'html'|'svg'|'png', scope?='visible'|'recent'|'all', lines?, unwrap?, max_bytes?}",
    ),
    spec(
        "capture.start",
        "Opt-in bounded output log to a new 0600 file; visible in capture.list. redact:true masks secret values per line (best effort); retention {keep?, max_age_ms?} first prunes older capture files in the same directory",
        "control",
        "{session, path, max_bytes?=8388608, overwrite?, redact?, retention?:{keep?, max_age_ms?}}",
    ),
    spec(
        "capture.stop",
        "Stop a log capture (a session that ends finishes its file and forgets the capture)",
        "control",
        "{session, delete?}",
    ),
    spec(
        "capture.prune",
        "Delete capture files in a directory that capture.start created (never other files) beyond the newest `keep` or older than max_age_ms; previews unless confirm:true",
        "control",
        "{dir, keep?, max_age_ms?, confirm?}",
    ),
    spec(
        "capture.list",
        "Active log captures with bytes written and truncation",
        "read",
        "{}",
    ),
    spec(
        "tape.parse",
        "Parse a tape (versioned workflow; `set`/${VAR} variables, `include` from the supplied includes); returns steps or line errors; runs nothing",
        "read",
        "{text, vars?:{name:string}, includes?:{name:text}}",
    ),
    spec(
        "tape.run",
        "Run a tape on a session; dry_run previews, otherwise confirm:true is required",
        "input",
        "{session, text, vars?:{name:string}, includes?:{name:text}, dry_run?, confirm?}",
    ),
    spec(
        "tape.record_start",
        "Start an explicit, visible recording of input to a session",
        "input",
        "{session}",
    ),
    spec(
        "tape.record_pause",
        "Pause or resume a recording (secrets prompts are also omitted automatically)",
        "input",
        "{session, paused}",
    ),
    spec(
        "tape.record_stop",
        "Stop recording and return an editable tape (a session that ends drops its recording, so stop it first)",
        "input",
        "{session}",
    ),
    spec(
        "buffer.set",
        "Store text in a named buffer, or the rolling unnamed ring when name is omitted",
        "input",
        "{name?, text, owner?, force?}",
    ),
    spec(
        "buffer.get",
        "Read a buffer (needs input scope: content may be sensitive)",
        "input",
        "{name}",
    ),
    spec(
        "buffer.list",
        "Buffers with sizes and redacted previews",
        "read",
        "{}",
    ),
    spec(
        "buffer.delete",
        "Delete a buffer",
        "input",
        "{name, owner?, force?}",
    ),
    spec(
        "buffer.paste",
        "Paste a buffer into a session through the paste safety policy",
        "input",
        "{name, session, confirm?}",
    ),
    spec(
        "copymode.enter",
        "Enter copy mode on a session (core-side; nothing reaches the program)",
        "input",
        "{session}",
    ),
    spec(
        "copymode.move",
        "Move: left right up down line_start line_end first_nonblank word_next word_prev paragraph_next paragraph_prev page_up page_down top bottom history_top history_bottom",
        "input",
        "{session, motion, count?}",
    ),
    spec(
        "copymode.select",
        "Start or change selection: char, line, rect, or off",
        "input",
        "{session, mode}",
    ),
    spec(
        "copymode.swap_ends",
        "Swap the selection anchor and cursor",
        "input",
        "{session}",
    ),
    spec(
        "copymode.search",
        "Move to the next/previous match of text on screen",
        "input",
        "{session, query, backward?}",
    ),
    spec(
        "copymode.yank",
        "Copy the selection (or cursor to line end) into a buffer and leave copy mode",
        "input",
        "{session, name?, to_end_of_line?, keep?}",
    ),
    spec("copymode.cancel", "Leave copy mode", "input", "{session}"),
    spec(
        "copymode.state",
        "Cursor, anchor, selection and selected text",
        "read",
        "{session}",
    ),
    spec(
        "plugin.link",
        "Link a directory plugin (plugin.json), pin its revision and stage it for approval; runs nothing",
        "control",
        "{dir}",
    ),
    spec(
        "plugin.install",
        "Copy a directory plugin into the data directory, pin it and stage it for approval; runs nothing",
        "control",
        "{dir}",
    ),
    spec(
        "plugin.unlink",
        "Remove a plugin and its copy; state is kept unless purge_state",
        "control",
        "{name, purge_state?}",
    ),
    spec(
        "plugin.cleanup",
        "Delete the state directory of a plugin that is no longer linked; needs confirm:true",
        "control",
        "{name, confirm:true}",
    ),
    spec(
        "plugin.disable",
        "Deactivate a plugin (hooks and actions stop)",
        "control",
        "{name}",
    ),
    spec(
        "plugin.info",
        "Plugin directory, pinned vs current revision, state directory",
        "read",
        "{name}",
    ),
    spec(
        "plugin.logs",
        "Recent plugin hook/action runs (bounded, redacted best-effort)",
        "read",
        "{name, limit?}",
    ),
    spec(
        "plugin.resolve_link",
        "Which active plugin link handlers match a URL, as data: the typed action and parameters to call under your own scope (nothing is run; handlers naming an action you may not call are listed as refused)",
        "read",
        "{url}",
    ),
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m) || crate::plugins::directory::split(m).is_some()
}
