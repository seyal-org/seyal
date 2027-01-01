//! Action specs: review, ship, events, settings.

use super::super::ActionSpec;

pub(super) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "review.comment",
        description: "Comment on lines of a diff (tree and base from changes.get) or of a checkpoint; give one of tree or checkpoint. side:old points at removed lines and needs base",
        scope: "control",
        params: "{path, checkpoint?, file, line, text, hunk?, author?, agent?, tree?:string, base?:string, end_line?:int, side?:new|old}",
    },
    ActionSpec {
        name: "review.list",
        description: "Review comments of a repository (or of one checkpoint), each with where it is now: current, moved, changed_around or outdated",
        scope: "read",
        params: "{path, checkpoint?, offset?:int, limit?:int}",
    },
    ActionSpec {
        name: "review.send",
        description: "Send comments that are neither outdated nor resolved to an agent as one prompt; what does not fit is listed in not_sent. message is a note on all of them (at most 2000 bytes, never cut). With run_id, a replacement agent under that name is refused. With unsent_only, comments already sent (and unchanged since) or being sent are left out and listed in skipped_sent. Pass automatic with the attribution_context from changes.get to recheck an automatically selected recipient",
        scope: "input",
        params: "{path, checkpoint?, agent, ids?, run_id?:string, holder?:string, message?:string, unsent_only?:bool, automatic?:string}",
    },
    ActionSpec {
        name: "review.edit",
        description: "Change the text of a review comment (a person only)",
        scope: "control",
        params: "{path, id:int, text}",
    },
    ActionSpec {
        name: "review.resolve",
        description: "Mark a review comment resolved, or reopen it with resolved:false",
        scope: "control",
        params: "{path, id:int, resolved?:bool}",
    },
    ActionSpec {
        name: "review.fixed",
        description: "An agent marks comments that review.send gave it as fixed. Only the agent in that session's pane may call it; a person uses review.resolve. Refused ids (unknown, sent to another agent, or edited after the send) come back in refused",
        scope: "input",
        params: "{session, ids:[int]}",
    },
    ActionSpec {
        name: "review.delete",
        description: "Delete a review comment (a person only)",
        scope: "control",
        params: "{path, id:int}",
    },
    ActionSpec {
        name: "ship.preview",
        description: "Preview shipping: branch, head, remote (credentials in a URL are never shown), changes, hooks; returns a plan. Each call records a plan (the 64 newest are kept), so it is a control action, not an observation",
        scope: "control",
        params: "{path, remote?, run_id?}",
    },
    ActionSpec {
        name: "ship.commit",
        description: "Commit all changes; confirm must equal the previewed digest",
        scope: "approve",
        params: "{plan, confirm, message}",
    },
    ActionSpec {
        name: "ship.push",
        description: "Push the exact commit (no force); confirm must equal the commit",
        scope: "approve",
        params: "{plan, confirm}",
    },
    ActionSpec {
        name: "ship.pr",
        description: "Open a PR for the pushed commit (no auto-merge)",
        scope: "approve",
        params: "{plan, confirm, title, body?, dry_run?}",
    },
    ActionSpec {
        name: "ship.merge_check",
        description: "Report conflicts and fast-forward for a branch; changes nothing",
        scope: "read",
        params: "{repo, branch, base?}",
    },
    ActionSpec {
        name: "ship.merge",
        description: "Merge a branch into the clean base checkout (ff|squash|merge); needs the digest ship.merge_check showed for these exact commits; never pushes, deletes the branch or skips hooks; restores the base on failure",
        scope: "approve",
        params: "{repo, branch, confirm, strategy?:ff|squash|merge, message?, base?}",
    },
    ActionSpec {
        name: "events.poll",
        description: "Events after a sequence number (long poll)",
        scope: "read",
        params: "{after?:int, timeout_ms?:int, limit?:int, boot?:string}",
    },
    ActionSpec {
        name: "settings.list",
        description: "Settings with value, default, type, section, scope (client or shared), whether changed; presentation:true adds a presentation object (window section, label, help, control kind, option labels, unit, group, consent, readonly); search by text (colour and color match alike), filter by section (the key's first part, not the window section), scope or changed; offset/limit take a page (no total or cursor: a page shorter than limit is the last)",
        scope: "read",
        params: "{query?, section?, scope?:client|shared, changed?, client?, presentation?:bool, offset?:int, limit?:int}",
    },
    ActionSpec {
        name: "settings.get",
        description: "One setting, with where its value comes from (default, shared or this client); presentation:true adds the presentation object",
        scope: "read",
        params: "{key, client?, presentation?:bool}",
    },
    ActionSpec {
        name: "settings.set",
        description: "Set a validated setting for everyone or for a client. Save a shared visual override in TOML with config:true.",
        scope: "control",
        params: "{key, value, client?, config?:bool, confirm?:bool}",
    },
    ActionSpec {
        name: "font.resolve",
        description: "Which fonts and size the terminal uses: your setting, else your terminal config (Ghostty), else defaults; with where each came from",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "settings.reset",
        description: "Reset one setting, a whole section, or everything (needs confirm) to defaults",
        scope: "control",
        params: "{key?, section?, all?, client?, confirm?, config?:bool}",
    },
    ActionSpec {
        name: "session.wait",
        description: "Wait until the screen contains text, or changes after a generation",
        scope: "read",
        params: "{session, contains?, after?, until_exit?, timeout_ms?}",
    },
];
