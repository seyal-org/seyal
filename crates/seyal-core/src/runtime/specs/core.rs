//! Action specs: core, actions and session.

use super::super::ActionSpec;

pub(super) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "actions.list",
        description: "List every action with its scope and parameters; presentation:true adds each row's customer title, description, group and visibility (the palette reads actions.search instead); offset/limit take a page, a short page is the last",
        scope: "read",
        params: "{presentation?, offset?, limit?}",
    },
    ActionSpec {
        name: "actions.search",
        description: "Palette search: fuzzy-rank actions by title, id and keywords, with each one's presentation (title, description, group, visibility), shortcuts and whether it is available here (with a machine-readable reason); catalogued:true leaves out actions the catalogue has no entry for (the palette lists only those); row:<kind> instead lists the menu of a row of that kind (layout, agent, tab, pane, workspace, host), in menu order: each result carries row {title, description, param (the parameter the row fills), preset, destructive}",
        scope: "read",
        params: "{query?, scopes?:[string], context?:{pane?, tab?, session?, workspace?, agent?, agents?, to?, task?, host_id?}, available?, visibility?:[string], catalogued?, limit?, offset?, brief?, row?}",
    },
    ActionSpec {
        name: "palette.scopes",
        description: "The words that narrow the palette to one kind of thing (SSH, Kubernetes, Forward), as they apply now: the shipped words, or those of the config file's [palette.scopes.<id>] tables",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "core.restrict",
        description: "Narrow this connection to scopes (read,input,task,control,admin,approve) and/or targets; cannot widen. Restricted connections are denied other panes, sessions and hosts. A token-bound socket may always narrow its own authority. grant marks the connection as acting for a grant of another machine, not a person (approved: for one call a person approved), and ending that grant ends its work; it cannot be undone",
        scope: "read",
        params: "{scopes?:[string], target?:{sessions?:[string], panes?:[string], hosts?:[string]}, grant?:{id:string, ttl_secs?:u64, approved?:bool}}",
    },
    ActionSpec {
        name: "core.info",
        description: "Runtime version and protocol version",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "session.create",
        description: "Start a session (login shell when argv is empty)",
        scope: "control",
        params: "{argv?:[string], cols?:u16, rows?:u16}",
    },
    ActionSpec {
        name: "session.list",
        description: "List sessions, optionally only the one with this id or whose name contains the text",
        scope: "read",
        params: "{match?}",
    },
    ActionSpec {
        name: "session.close",
        description: "Kill and remove a session",
        scope: "control",
        params: "{session}",
    },
    ActionSpec {
        name: "session.rename",
        description: "Rename a session without changing its stable ID",
        scope: "control",
        params: "{session, name}",
    },
    ActionSpec {
        name: "session.send_text",
        description: "Type text into a session exactly as given",
        scope: "input",
        params: "{session, text}",
    },
    ActionSpec {
        name: "session.type_text",
        description: "Send committed human text to a session",
        scope: "input",
        params: "{session, text}",
    },
    ActionSpec {
        name: "session.insert_path",
        description: "Insert a shell-quoted path without executing it",
        scope: "input",
        params: "{session, path}",
    },
    ActionSpec {
        name: "session.paste",
        description: "Paste text into a session; text over one message (16 KiB) is sent with bulk.transfer and named here by bulk",
        scope: "input",
        params: "{session, text?, bulk?}",
    },
    ActionSpec {
        name: "session.paste_image",
        description: "Paste an image file path as text into a session (bracketed paste)",
        scope: "input",
        params: "{session, path, remote_host?, remote_path?}",
    },
    ActionSpec {
        name: "session.send_key",
        description: "Send one key (e.g. Enter, Ctrl-c via ctrl:true)",
        scope: "input",
        params: "{session, key, ctrl?, alt?, shift?, logo?, text?, option_as_alt?:bool}",
    },
    ActionSpec {
        name: "session.select",
        description: "Update a terminal text selection",
        scope: "input",
        params: "{session, select}",
    },
    ActionSpec {
        name: "session.mouse",
        description: "Send a mouse event to a terminal session",
        scope: "input",
        params: "{session, event}",
    },
    ActionSpec {
        name: "session.wheel",
        description: "Scroll a terminal session",
        scope: "input",
        params: "{session, lines, x?:integer, y?:integer, mods?:object}",
    },
    ActionSpec {
        name: "session.select_drag",
        description: "Extend the selection to a cell while scrolling the view by lines (what dragging past the edge does)",
        scope: "input",
        params: "{session, x, y, scroll_lines?}",
    },
    ActionSpec {
        name: "session.select_end",
        description: "The pointer was released: with term.copy_on_release (or copy:true) the selected text goes to the local clipboard; the selection stays",
        scope: "input",
        params: "{session, copy?}",
    },
    ActionSpec {
        name: "session.selection",
        description: "Read selected terminal text for copying",
        scope: "read",
        params: "{session}",
    },
    ActionSpec {
        name: "session.hyperlink_at",
        description: "Read the hyperlink under a viewport cell",
        scope: "read",
        params: "{session, x, y}",
    },
    ActionSpec {
        name: "session.resize",
        description: "Resize a session",
        scope: "control",
        params: "{session, cols, rows, cell_w?, cell_h?}",
    },
    ActionSpec {
        name: "session.read",
        description: "Visible screen as plain text plus generation",
        scope: "read",
        params: "{session}",
    },
    ActionSpec {
        name: "session.screen",
        description: "Structured screen (cells, colors, cursor)",
        scope: "read",
        params: "{session}",
    },
    ActionSpec {
        name: "session.hints",
        description: "Find visible URLs, paths and hashes in one session",
        scope: "read",
        params: "{session}",
    },
];
