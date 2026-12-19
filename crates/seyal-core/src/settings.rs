//! Validated settings. Every setting is declared once (key, type, default, description) so the CLI,
//! MCP and terminal settings UI all discover and validate the same way. Persisted as JSON.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

#[derive(Clone, Copy)]
pub enum Kind {
    Bool,
    Int(i64, i64),
    Text,
    Color,
    ColorPalette,
    Choice(&'static [&'static str]),
}

pub struct Def {
    pub key: &'static str,
    pub kind: Kind,
    pub default: fn() -> Value,
    pub description: &'static str,
}

/// Settings only a person may change: the MCP grant; the two that let Seyal contact a host on its
/// own (the update check and where it asks); and every `timeline.*` key, because each changes
/// what is recorded or how long it is kept (turning snapshots on exposes past screens, turning
/// anything off or shrinking the age erases records). A caller without `approve` cannot set or
/// reset them.
pub(crate) const CONSENT_KEYS: [&str; 10] = [
    "mcp.grant",
    "update.auto_check",
    "update.release_source",
    "timeline.states",
    "timeline.snapshots",
    "timeline.scope",
    "timeline.snapshot_interval_secs",
    "timeline.pane_bytes",
    "timeline.total_bytes",
    "timeline.max_age_mins",
];

pub(crate) fn is_consent_key(key: &str) -> bool {
    CONSENT_KEYS.contains(&key)
}

/// Refuses a consent key to a caller without `approve`.
pub(crate) fn require_consent(key: &str) -> Result<(), crate::proto::ErrorBody> {
    if CONSENT_KEYS.contains(&key) && !crate::access::current().has("approve") {
        return Err(err(
            "denied",
            format!("{key} is the user's opt-in; changing it needs scope approve"),
        ));
    }
    Ok(())
}

pub const DEFS: &[Def] = &[
    Def {
        key: "confirm.pane",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Ask before closing a pane that is running a program (an idle pane closes at once and can be reopened; turned off by \"Don't ask again\")",
    },
    Def {
        key: "confirm.tab",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Ask before closing a tab that has nothing running (turned off by \"Don't ask again\")",
    },
    Def {
        key: "confirm.workspace",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Ask before closing a workspace that has nothing running (turned off by \"Don't ask again\")",
    },
    Def {
        key: "quit.behavior",
        kind: Kind::Choice(&["ask", "keep", "stop"]),
        default: || json!("ask"),
        description: "Closing the window or quitting Seyal: ask what to do with running programs and agents, keep them running in the background, or stop everything (stop still asks while an agent is working or needs you)",
    },
    Def {
        key: "mux.last_tab_behavior",
        kind: Kind::Choice(&["keep_empty", "close_session"]),
        default: || json!("keep_empty"),
        description: "Behavior when the last tab closes",
    },
    Def {
        key: "mux.undo_close_secs",
        kind: Kind::Int(0, 300),
        default: || json!(10),
        description: "Seconds to retain closed pane sessions for undo",
    },
    Def {
        key: "mux.minimum_pane_cells",
        kind: Kind::Int(1, 200),
        default: || json!(8),
        description: "Minimum width and height for pane resize operations",
    },
    Def {
        key: "ui.font",
        kind: Kind::Text,
        default: || json!("system"),
        description: "The interface font: `system` (the platform interface face), or a comma-separated list of family names, the first installed one used",
    },
    Def {
        key: "ui.sidebar",
        kind: Kind::Choice(&["hidden", "collapsed", "expanded"]),
        default: || json!("expanded"),
        description: "The sidebar: hidden, a rail of tab tiles (`collapsed`), or full rows. Shown, it always lists agents and background processes below the tabs",
    },
    Def {
        key: "ui.project_markers",
        kind: Kind::Text,
        default: || json!(".git,.hg,.jj,.svn"),
        description: "File or folder names (comma-separated) that mark the root of a project: a tab nobody renamed is named after the nearest folder above its shell that holds one. Empty uses the default",
    },
    Def {
        key: "ui.tabs",
        kind: Kind::Choice(&["sidebar", "titlebar"]),
        default: || json!("sidebar"),
        description: "Where the active workspace's tabs are listed: in the sidebar, or as tabs in the title bar. With the tabs in the title bar the sidebar stays and shows only agents and background processes. They are in the title bar whenever the sidebar is hidden or does not fit",
    },
    Def {
        key: "ui.right_panel",
        kind: Kind::Choice(&["auto", "changes", "files", "activity", "hidden"]),
        default: || json!("hidden"),
        description: "The panel on the right: the focused pane's changed files and diff, its folder, or the agents and background work; hidden until opened, and auto shows it while the pane has an agent or its repository has changes",
    },
    Def {
        key: "ui.right_panel_width",
        kind: Kind::Int(240, 640),
        default: || json!(310),
        description: "Right panel width in points; drag its left edge to change it, double-click the edge to return to this default",
    },
    Def {
        key: "ui.sidebar_width",
        kind: Kind::Int(12, 80),
        default: || json!(41),
        description: "Sidebar width in cells when expanded; dragging it narrower than the rail threshold switches to the rail",
    },
    Def {
        key: "ui.sidebar_mode",
        kind: Kind::Choice(&["tabs", "panes", "workspaces"]),
        default: || json!("panes"),
        description: "What the sidebar lists: the active workspace's tabs (tabs), those tabs with the active tab's panes under them (panes), or every workspace with its tabs nested under it (workspaces)",
    },
    Def {
        key: "ui.sidebar_padding",
        kind: Kind::Int(0, 24),
        default: || json!(14),
        description: "Horizontal sidebar padding in logical points",
    },
    Def {
        key: "ui.sidebar_spacing",
        kind: Kind::Int(0, 20),
        default: || json!(2),
        description: "Space between sidebar rows in logical points",
    },
    Def {
        key: "ui.agents_height",
        kind: Kind::Int(0, 4000),
        default: || json!(224),
        description: "Height in points of the sidebar's Agents & processes section; drag its divider to change it. The window keeps it within what fits",
    },
    Def {
        key: "ui.agents_collapsed",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Fold the sidebar's Agents & processes section to its header; click the header to fold or open it",
    },
    Def {
        key: "ui.shortcut_hints",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Hold the command key alone to show each tab, workspace and button's shortcut as a small badge; any other key, a click or leaving the window hides them",
    },
    Def {
        key: "ui.shortcut_hints_delay_ms",
        kind: Kind::Int(150, 2000),
        default: || json!(450),
        description: "How long the command key is held alone before shortcut hints show, in milliseconds",
    },
    Def {
        key: "ui.tab_hover_delay_ms",
        kind: Kind::Int(150, 2000),
        default: || json!(600),
        description: "How long the pointer rests on a tab before a card lists its panes, in milliseconds",
    },
    Def {
        key: "ui.text_size",
        kind: Kind::Int(8, 32),
        default: || json!(12),
        description: "Text size of interface text (sidebar, tabs, popovers) in points",
    },
    Def {
        key: "ui.appearance",
        kind: Kind::Choice(&["system", "light", "dark"]),
        default: || json!("system"),
        description: "Application appearance: system follows the operating system, or always light or dark. Chooses which of ui.light_palette and ui.dark_palette is in force",
    },
    Def {
        key: "ui.light_palette",
        kind: Kind::Choice(&["light", "sand"]),
        default: || json!("light"),
        description: "The theme for light appearance: the window chrome, pane cards and the terminal colours (unless term.theme says otherwise)",
    },
    Def {
        key: "ui.dark_palette",
        kind: Kind::Choice(&["graphite", "aurora"]),
        default: || json!("graphite"),
        description: "The theme for dark appearance: the window chrome, pane cards and the terminal colours (unless term.theme says otherwise)",
    },
    Def {
        key: "ui.accent",
        kind: Kind::Color,
        default: || json!(""),
        description: "Application accent override (#RRGGBB), or empty for the palette default",
    },
    Def {
        key: "ui.workspace_colors",
        kind: Kind::ColorPalette,
        default: || json!("#3662e3,#439288,#ca3a31,#883ae1"),
        description: "Four workspace swatches in order, repeated across additional workspaces",
    },
    Def {
        key: "ui.status_working",
        kind: Kind::Color,
        default: || json!("#3662e3"),
        description: "Colour for verified agent activity",
    },
    Def {
        key: "ui.status_waiting",
        kind: Kind::Color,
        default: || json!("#e08a1e"),
        description: "Colour for verified input or approval requests",
    },
    Def {
        key: "ui.status_running",
        kind: Kind::Color,
        default: || json!("#2fa14a"),
        description: "Colour for a running command or successful completion",
    },
    Def {
        key: "ui.status_failed",
        kind: Kind::Color,
        default: || json!("#d9453b"),
        description: "Colour for a verified failure",
    },
    Def {
        key: "ui.status_idle",
        kind: Kind::Color,
        default: || json!("#97a2b6"),
        description: "Colour for verified idle state",
    },
    Def {
        key: "ui.pane_header",
        kind: Kind::Choice(&["minimal", "compact", "detailed"]),
        default: || json!("minimal"),
        description: "What the one-row pane header shows after the title: minimal the folder, compact the program, detailed both",
    },
    Def {
        key: "ui.show_pane_header",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Show the pane header and its controls",
    },
    Def {
        key: "ui.show_pane_cwd",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Show the working directory in pane details",
    },
    Def {
        key: "palette.keep_advanced",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Keep advanced commands visible in the command palette between openings",
    },
    Def {
        key: "ui.show_process",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Show the active process name",
    },
    Def {
        key: "ui.show_process_icon",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Show a process tile (a coloured monogram of the foreground program) on sidebar rows and the rail",
    },
    Def {
        key: "ui.process_icons_context",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Let a shell at its prompt take its tile from the folder it is in (a Cargo.toml, package.json, .git and so on) instead of the plain shell tile; the marker files are the manifest's @marker lines",
    },
    Def {
        key: "ui.process_icons",
        kind: Kind::Text,
        default: || json!(""),
        description: "Extra process-tile entries, separated by semicolons: a glyph (see docs/config.md for the list), a #RRGGBB colour and the program names it stands for, for example \"git #ef6a3a jj; test #2fa36b mytests\". @marker FILE glyph lines choose the tile of a shell by the files in its folder, and @launcher NAME [WORD...] lines name programs that run another (sudo, uv run). They come before the shipped list; a program in no entry gets a run glyph in a hue taken from its name",
    },
    Def {
        key: "ui.show_pane_status",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Show verified pane status",
    },
    Def {
        key: "ui.pane_signals",
        kind: Kind::Choice(&["classic", "quiet", "full"]),
        default: || json!("quiet"),
        description: "Pane state signals: classic shows only the header status, quiet also marks panes that need you or failed, full adds a ring and motion while the window is visible and focused",
    },
    Def {
        key: "ui.status_item",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Show Seyal in the macOS menu bar: an icon that lists the agents and notices and reaches the window while it is in the background or minimised",
    },
    Def {
        key: "ui.toasts",
        kind: Kind::Choice(&["all", "important", "off"]),
        default: || json!("important"),
        description: "Pop-up notices: important shows errors, agents that need you or fail, and brief feedback for what you just did; all also shows agents that finish; off shows none and keeps every item in the notification centre with a count",
    },
    Def {
        key: "ui.pane_padding",
        kind: Kind::Int(0, 24),
        default: || json!(18),
        description: "Padding between a pane's side edges and its terminal text in logical points; the bottom edge keeps 4 less, and under a header the text starts 4 below it",
    },
    Def {
        key: "ui.pane_gap",
        kind: Kind::Int(0, 16),
        default: || json!(10),
        description: "Spacing between split panes, and half of it around the pane grid, in logical points",
    },
    Def {
        key: "ui.window_inset",
        kind: Kind::Int(0, 16),
        default: || json!(5),
        description: "Margin between the pane grid and the window's side edges in logical points, so rounded window corners do not clip a pane on macOS (0 turns it off; full screen has none)",
    },
    Def {
        key: "ui.border_width",
        kind: Kind::Int(0, 4),
        default: || json!(1),
        description: "Pane and navigator border width in logical points",
    },
    Def {
        key: "ui.corner_radius",
        kind: Kind::Int(0, 16),
        default: || json!(5),
        description: "Selection and control corner radius in logical points",
    },
    Def {
        key: "ui.pane_radius",
        kind: Kind::Int(0, 16),
        default: || json!(14),
        description: "Pane corner radius in logical points",
    },
    Def {
        key: "ui.sidebar_row",
        kind: Kind::Text,
        default: || json!("{name}  {state}"),
        description: "Sidebar row text with {name}, {state}, {tabs}, {kind} and {host}",
    },
    Def {
        key: "agents.auto_tab_cap",
        kind: Kind::Int(0, 64),
        default: || json!(4),
        description: "Agents started with placement auto split the pane until the tab holds this many panes, then open a new tab (0: never open one for that reason)",
    },
    Def {
        key: "agents.auto_scheme",
        kind: Kind::Choice(&["longest_side", "tab"]),
        default: || json!("longest_side"),
        description: "Where an auto-placed agent splits: the longer side of the focused pane (a grid), or the tab's own insertion scheme",
    },
    Def {
        key: "agents.spawn_max_children",
        kind: Kind::Int(0, 64),
        default: || json!(4),
        description: "Most panes, sessions and agents a tool inside a pane may start below it; more needs a person's approval",
    },
    Def {
        key: "agents.spawn_max_depth",
        kind: Kind::Int(1, 4),
        default: || json!(2),
        description: "Deepest spawn tree a tool inside a pane may create; deeper needs a person's approval",
    },
    Def {
        key: "agents.wrappers",
        kind: Kind::Text,
        default: || json!(""),
        description: "Wrapper process names (comma-separated or JSON array) to merge with manifest defaults for automatic agent detection",
    },
    Def {
        key: "activity.ignore",
        kind: Kind::Text,
        default: || json!(""),
        description: "Program names (comma-separated or JSON array) the inbox's Working group leaves out of background work, e.g. helper processes an agent starts",
    },
    Def {
        key: "activity.max_items",
        kind: Kind::Int(1, 1000),
        default: || json!(100),
        description: "Most agents and most background items activity.state reports",
    },
    Def {
        key: "activity.min_age_secs",
        kind: Kind::Int(0, 60),
        default: || json!(2),
        description: "Seconds a program in front of a shell runs before it is listed as running, so instant commands do not flicker",
    },
    Def {
        key: "activity.show_args",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Show a background process's full command line (credentials masked) instead of only its program name",
    },
    Def {
        key: "agents.autodetect",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Automatically create agent records when processes matching the manifest appear in a pane",
    },
    Def {
        key: "agents.detect_interval_ms",
        kind: Kind::Int(0, 60000),
        default: || json!(1000),
        description: "How often the supervisor checks for auto-detectable agents; 0 disables detection",
    },
    Def {
        key: "layout.autobalance",
        kind: Kind::Bool,
        default: || json!(true),
        description: "After a split, close, move or rotate, share each row and column equally; off keeps the ratios as dragged",
    },
    Def {
        key: "mux.zoom_focus",
        kind: Kind::Choice(&["unzoom", "follow", "keep"]),
        default: || json!("unzoom"),
        description: "Focusing another pane while one is zoomed: unzoom, move the zoom to it, or keep the zoom and only record the focus",
    },
    Def {
        key: "mux.column_presets",
        kind: Kind::Text,
        default: || json!("0.33,0.5,0.66,1.0"),
        description: "Widths (0.2 to 1.0 of the tab, comma separated) that layout.columns.cycle steps through",
    },
    Def {
        key: "workspace.name_adjectives",
        kind: Kind::Text,
        default: || json!(crate::workspace_names::DEFAULT_ADJECTIVES),
        description: "Adjectives (comma separated) for generated workspace names such as quiet-harbor; a workspace.create without a name picks one adjective and one noun and avoids names already in use",
    },
    Def {
        key: "workspace.name_nouns",
        kind: Kind::Text,
        default: || json!(crate::workspace_names::DEFAULT_NOUNS),
        description: "Nouns (comma separated) for generated workspace names such as quiet-harbor",
    },
    Def {
        key: "terminal.shell_integration",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Make the login shell (zsh, bash, fish) report prompts, command status and its directory; applies to shells started afterwards, never to an explicit program",
    },
    Def {
        key: "terminal.click_to_move_cursor",
        kind: Kind::Bool,
        default: || json!(true),
        description: "A plain click on the shell's command line moves its text cursor there (needs the shell integration's prompt marks; never when a program asked for the mouse)",
    },
    Def {
        key: "mux.cwd_inherit",
        kind: Kind::Choice(&["none", "source"]),
        default: || json!("source"),
        description: "Where a new split or tab starts: the shell's default, or the directory the source pane reports",
    },
    Def {
        key: "mux.drop_preview_delay_ms",
        kind: Kind::Int(0, 2000),
        default: || json!(150),
        description: "How long a dragged pane hovers over a target before its drop preview shows",
    },
    Def {
        key: "term.title_template",
        kind: Kind::Text,
        default: || json!("{title}"),
        description: "Pane title text with {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab} and {host}",
    },
    Def {
        key: "term.font_family",
        kind: Kind::Text,
        default: || json!("monospace"),
        description: "Font family for the terminal",
    },
    Def {
        key: "term.font_size",
        kind: Kind::Int(6, 72),
        default: || json!(14),
        description: "Font size in points",
    },
    Def {
        key: "term.font_style",
        kind: Kind::Choice(&["normal", "italic"]),
        default: || json!("normal"),
        description: "Terminal font style",
    },
    Def {
        key: "term.font_fallback",
        kind: Kind::Text,
        default: || json!(""),
        description: "Additional font family preference",
    },
    Def {
        key: "term.font_fallbacks",
        kind: Kind::Text,
        default: || json!("JetBrains Mono,SF Mono,Menlo"),
        description: "Comma-separated font family fallback chain when primary font is unavailable",
    },
    Def {
        key: "term.font_ligatures",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Enable standard and contextual font ligatures",
    },
    Def {
        key: "term.line_height",
        kind: Kind::Int(80, 200),
        default: || json!(100),
        description: "Line height as a percentage of the font default",
    },
    Def {
        key: "term.theme",
        kind: Kind::Choice(&[
            "app",
            "terminal_config",
            "porcelain",
            "sand",
            "graphite",
            "aurora",
            "shell",
            "auto",
            "dark",
            "light",
        ]),
        default: || json!("app"),
        description: "Terminal colours: app (the default) uses the theme chosen for the current appearance (ui.light_palette or ui.dark_palette), so the whole app matches. To override on purpose: terminal_config follows your terminal config file's theme, else the system light or dark appearance; porcelain, sand, graphite or aurora pins that theme's terminal colours; shell applies no palette of ours. auto, dark and light are values older versions of Seyal wrote and now mean app",
    },
    Def {
        key: "term.theme_file",
        kind: Kind::Text,
        default: || json!(""),
        description: "Path to a terminal colour theme in any format accepted by theme.import",
    },
    Def {
        key: "term.theme_mode",
        kind: Kind::Choice(&["fixed", "auto"]),
        default: || json!("fixed"),
        description: "fixed uses term.theme; auto switches between term.theme_light and term.theme_dark as the appearance a client reports changes. Their default names, light and dark, mean the app theme for that appearance",
    },
    Def {
        key: "term.theme_light",
        kind: Kind::Text,
        default: || json!("light"),
        description: "Theme (built-in or saved name) for a light appearance in auto mode",
    },
    Def {
        key: "term.theme_dark",
        kind: Kind::Text,
        default: || json!("dark"),
        description: "Theme (built-in or saved name) for a dark appearance in auto mode",
    },
    Def {
        key: "term.copy_on_release",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Copy the selection to the clipboard when the pointer is released",
    },
    Def {
        key: "term.cursor_style",
        kind: Kind::Choice(&["block", "bar", "underline"]),
        default: || json!("block"),
        description: "Default cursor shape",
    },
    Def {
        key: "term.cursor_blink",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Blink the cursor",
    },
    Def {
        key: "term.scrollback_bytes",
        kind: Kind::Int(100_000, 1_000_000_000),
        default: || json!(10_000_000),
        description: "Scrollback limit per pane in bytes",
    },
    Def {
        key: "integrations.auto_register",
        kind: Kind::Bool,
        default: || json!(true),
        description: "On start, register Seyal's MCP server with installed agent CLIs (Claude, Codex), only while mcp.grant is also on",
    },
    Def {
        key: "integrations.auto_register_status",
        kind: Kind::Text,
        default: || json!("Not run"),
        description: "Latest automatic Claude and Codex MCP registration result",
    },
    Def {
        key: "update.auto_check",
        kind: Kind::Bool,
        default: || json!(false),
        description: "At most once a day on start, look for a newer Seyal release (one request to the release source, no identifier sent). Off unless you turn it on; \"update: check for updates\" in the palette checks on request",
    },
    Def {
        key: "update.release_source",
        kind: Kind::Text,
        default: || json!(""),
        description: "https address of the latest-release document the update check reads. Empty uses the project's GitHub releases (see docs/config.md)",
    },
    Def {
        key: "update.last_check_status",
        kind: Kind::Text,
        default: || json!(""),
        description: "UTC date (YYYY.MM.DD) of the latest automatic update check; it keeps the check to once a day (a record, not a preference)",
    },
    Def {
        key: "browser.executable",
        kind: Kind::Text,
        default: || json!(""),
        description: "Browser the agent browser runs: a program name on PATH or a full path to any Chromium-family browser. Empty finds one (see docs/config.md)",
    },
    Def {
        key: "browser.headed",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Open agent browsers as visible windows by default (browser.open headed:true does it for one)",
    },
    Def {
        key: "browser.allowed_schemes",
        kind: Kind::Text,
        default: || json!("http,https,about,data"),
        description: "URL schemes the agent browser may load (comma separated); add file to allow local files",
    },
    Def {
        key: "browser.max_instances",
        kind: Kind::Int(1, 32),
        default: || json!(4),
        description: "Most agent browsers open at once",
    },
    Def {
        key: "browser.extra_args",
        kind: Kind::Text,
        default: || json!(""),
        description: "Extra command-line flags for the agent browser (space separated), e.g. a proxy or window size",
    },
    Def {
        key: "mcp.profile",
        kind: Kind::Choice(&["curated", "full"]),
        default: || json!("curated"),
        description: "Tools the MCP server offers agents: a short curated set, or every action",
    },
    Def {
        key: "mcp.grant",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Let installed agents use Seyal through the MCP adapter (the mcp profile: observe, type into panes, run tasks and control layout; approvals, settings, secrets and tokens stay out of reach). On by default for a fresh install; an existing install keeps its earlier choice. Off, an adapter without a token holds nothing",
    },
    Def {
        key: "mcp.tools_allow",
        kind: Kind::Text,
        default: || json!(""),
        description: "Extra action names (comma separated) to expose as MCP tools in the curated profile",
    },
    Def {
        key: "mcp.tools_deny",
        kind: Kind::Text,
        default: || json!(""),
        description: "MCP tool names (comma separated) to hide from agents",
    },
    Def {
        key: "term.reduced_motion",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Disable animations (also honors the OS setting)",
    },
    Def {
        key: "term.animations",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Enable pane and popover animations",
    },
    Def {
        key: "term.focus_follows_pointer",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Focus the pane under the pointer when it moves",
    },
    Def {
        key: "agent.report_ttl_secs",
        kind: Kind::Int(5, 86_400),
        default: || json!(120),
        description: "How long a reported agent state overrides observation",
    },
    Def {
        key: "agent.wait_max_secs",
        kind: Kind::Int(60, 86_400),
        default: || json!(900),
        description: "The longest a reported approval or question keeps an agent blocked when no hook reports it answered",
    },
    Def {
        key: "agent.hook_post_tool",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Install an agent hook that runs after every tool call, so an answered approval ends at once (one process per tool call; any finished tool ends a pending approval; reinstall hooks after changing it)",
    },
    Def {
        key: "agent.human_grace_secs",
        kind: Kind::Int(0, 60),
        default: || json!(3),
        description: "Automation waits this long after a person last typed",
    },
    Def {
        key: "timeline.states",
        kind: Kind::Bool,
        default: || json!(true),
        description: "Record each pane's state changes (working, needs you, failed, done, idle, background with an agent's reported wait, unknown when the header shows none) in memory for pane.timeline; no screen content, nothing is written to disk",
    },
    Def {
        key: "timeline.snapshots",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Opt in: also keep masked screen snapshots in memory (never on disk, empty after a restart) for pane.snapshot_at, readable by any caller allowed to read the pane for as long as timeline.max_age_mins; taken at state changes, at exit and at most every snapshot_interval_secs while the screen changes",
    },
    Def {
        key: "timeline.scope",
        kind: Kind::Choice(&["agents", "all"]),
        default: || json!("agents"),
        description: "Which panes the timeline records: those with an agent, or every pane",
    },
    Def {
        key: "timeline.snapshot_interval_secs",
        kind: Kind::Int(2, 300),
        default: || json!(10),
        description: "Fewest seconds between two interval snapshots of one pane",
    },
    Def {
        key: "timeline.pane_bytes",
        kind: Kind::Int(65_536, 268_435_456),
        default: || json!(4_194_304),
        description: "Most memory one pane's timeline may use in bytes, counting the last screen it holds (estimated) and its state segments; the oldest snapshots go first",
    },
    Def {
        key: "timeline.total_bytes",
        kind: Kind::Int(262_144, 2_147_483_648),
        default: || json!(33_554_432),
        description: "Most memory all timelines together may use in bytes, counted the same way; the oldest snapshots go first, then held screens, then old segments (each pane keeps one)",
    },
    Def {
        key: "timeline.max_age_mins",
        kind: Kind::Int(1, 1440),
        default: || json!(60),
        description: "Minutes a state segment or snapshot is kept",
    },
    Def {
        key: "term.bell",
        kind: Kind::Choice(&["visual", "audio", "both", "none"]),
        default: || json!("visual"),
        description: "How a bell is announced; none suppresses session.bell events",
    },
    Def {
        key: "term.bell_min_interval_ms",
        kind: Kind::Int(0, 60_000),
        default: || json!(1000),
        description: "Minimum gap between bell announcements per session",
    },
    Def {
        key: "term.paste_warning",
        kind: Kind::Choice(&["unsafe", "never"]),
        default: || json!("unsafe"),
        description: "Ask before pasting multiline or control-character text",
    },
    Def {
        key: "notify.channel",
        kind: Kind::Choice(&["in_app", "system", "outer", "off"]),
        default: || json!("in_app"),
        description: "Where alerts for finished or waiting agents show: in the app, as a system notice, in the outer terminal, or not at all",
    },
    Def {
        key: "notify.delay_ms",
        kind: Kind::Int(0, 30_000),
        default: || json!(0),
        description: "How long a client waits before showing an alert (it drops it if seen meanwhile)",
    },
    Def {
        key: "notify.position",
        kind: Kind::Choice(&["top_right", "top_left", "bottom_right", "bottom_left"]),
        default: || json!("top_right"),
        description: "Corner where in-app alerts appear",
    },
    Def {
        key: "notify.sound_done",
        kind: Kind::Text,
        default: || json!("chime"),
        description: "Sound name for a finished agent (empty: silent)",
    },
    Def {
        key: "notify.sound_request",
        kind: Kind::Text,
        default: || json!("ping"),
        description: "Sound name for an agent waiting for a decision (empty: silent)",
    },
    Def {
        key: "notify.subagents",
        kind: Kind::Choice(&["suppress", "show"]),
        default: || json!("suppress"),
        description: "Whether sub-agents raise their own alerts",
    },
    Def {
        key: "keys.prefix",
        kind: Kind::Text,
        default: || json!("ctrl+b"),
        description: "Prefix chords for key sequences, comma separated (at most three aliases)",
    },
    Def {
        key: "keys.sequence_timeout_ms",
        kind: Kind::Int(200, 10_000),
        default: || json!(900),
        description: "How long a started key sequence waits for its next chord before cancelling",
    },
    Def {
        key: "keys.repeat_ms",
        kind: Kind::Int(0, 5000),
        default: || json!(600),
        description: "How long a repeatable binding stays armed after it ran (0: never)",
    },
    Def {
        key: "core.restore",
        kind: Kind::Choice(&["on", "off"]),
        default: || json!("on"),
        description: "Recreate the saved layout with new shells when the daemon starts",
    },
    Def {
        key: "clipboard.remote_write",
        kind: Kind::Bool,
        default: || json!(false),
        description: "Allow clipboard writes that come from a remote origin",
    },
    Def {
        key: "remote.stale_secs",
        kind: Kind::Int(5, 86_400),
        default: || json!(60),
        description: "A remote host not heard from for this long is reported stale",
    },
    Def {
        key: "jobs.retention_secs",
        kind: Kind::Int(0, 604_800),
        default: || json!(3600),
        description: "How long a finished job and its log are kept (a job may override)",
    },
    Def {
        key: "shell.program",
        kind: Kind::Text,
        default: || json!(""),
        description: "Shell to start (empty: login shell)",
    },
    Def {
        key: "terminal.image_paste",
        kind: Kind::Choice(&["auto", "path", "ctrl_v"]),
        default: || json!("auto"),
        description: "How to paste images: auto -> file path when the clipboard has an image and no text, path -> file path whenever there is an image, ctrl_v -> never paste an image",
    },
];

/// Whether a setting is about how one client looks and feels (it may differ per client) or
/// about the shared session (it is the same for everyone).
pub fn scope_of(key: &str) -> &'static str {
    if key.starts_with("ui.")
        || key.starts_with("term.font_")
        || key.starts_with("term.theme")
        || key.starts_with("term.cursor_")
        || matches!(
            key,
            "term.line_height"
                | "term.copy_on_release"
                | "term.reduced_motion"
                | "term.animations"
                | "term.focus_follows_pointer"
                | "term.bell"
        )
    {
        "client"
    } else {
        "shared"
    }
}

/// Most clients and settings per client that keep their own values.
const MAX_CLIENTS: usize = 32;

pub(crate) fn is_rgb_hex(value: &str) -> bool {
    value
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub(crate) fn validate(d: &Def, v: &Value) -> Result<(), String> {
    if d.key == "keys.prefix"
        && let Some(text) = v.as_str()
    {
        let (ok, bad) = crate::workspace::keys::parse_prefixes(text);
        if !bad.is_empty() || (ok.len() == 1 && text.trim().is_empty()) {
            return Err(format!("keys.prefix: {}", bad.join("; ")));
        }
    }
    match d.kind {
        Kind::Color if v.as_str().is_some_and(|s| s.is_empty() || is_rgb_hex(s)) => Ok(()),
        Kind::Color => Err(format!("{} must be #RRGGBB or empty", d.key)),
        Kind::ColorPalette
            if v.as_str().is_some_and(|s| {
                s.len() <= 64
                    && s.split(',').count() == 4
                    && s.split(',').all(|c| is_rgb_hex(c.trim()))
            }) =>
        {
            Ok(())
        }
        Kind::ColorPalette => Err(format!(
            "{} must be four comma-separated #RRGGBB colours",
            d.key
        )),
        Kind::Bool if v.is_boolean() => Ok(()),
        Kind::Int(lo, hi) => match v.as_i64() {
            Some(n) if (lo..=hi).contains(&n) => Ok(()),
            _ => Err(format!("{} must be an integer in {lo}..={hi}", d.key)),
        },
        Kind::Text
            if v.as_str()
                .is_some_and(|s| s.len() <= 1024 && !s.contains('\0')) =>
        {
            Ok(())
        }
        Kind::Choice(c) if v.as_str().is_some_and(|s| c.contains(&s)) => Ok(()),
        Kind::Choice(c) => Err(format!("{} must be one of {c:?}", d.key)),
        Kind::Bool => Err(format!("{} must be true or false", d.key)),
        Kind::Text => Err(format!(
            "{} must be text without NUL (max 1024 bytes)",
            d.key
        )),
    }
}

#[derive(Default)]
pub struct Settings {
    pub values: BTreeMap<String, Value>,
    pub file: Option<PathBuf>,
    /// Values a client set for itself (client-scoped settings only); not persisted.
    pub per_client: BTreeMap<String, BTreeMap<String, Value>>,
    pub store: crate::store_schema::StoreStatus,
    /// Counts changes not yet written; shared with the runtime's writer (`store_writer`).
    pub(crate) dirty: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// What a person approved for each consent key, and what they declined (`consent.rs`).
    pub(crate) consent: crate::consent::Consent,
}

/// On-disk schema of settings.json (0 was the bare map).
pub const STORE_SCHEMA: u32 = 1;

fn path_exists_or_unreadable(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

impl Settings {
    /// Load a settings store, treating any durable store file as an existing installation.
    pub fn load(file: Option<PathBuf>) -> Settings {
        let existing = file.as_ref().is_some_and(|f| path_exists_or_unreadable(f));
        Self::load_for_install(file, existing)
    }

    /// Loads settings using evidence captured before startup may create state files.
    pub(crate) fn load_for_install(file: Option<PathBuf>, existing_install: bool) -> Settings {
        let mut s = Settings {
            values: BTreeMap::new(),
            file,
            per_client: BTreeMap::new(),
            store: Default::default(),
            dirty: Default::default(),
            consent: Default::default(),
        };
        let mut loaded: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(f) = &s.file {
            let (payload, st) = crate::store_schema::open_as::<BTreeMap<String, Value>>(
                f,
                STORE_SCHEMA,
                &|_, p| Some(p),
            );
            s.store = st;
            loaded = payload.unwrap_or_default();
        }
        let record = loaded.remove(crate::consent::STORE_KEY);
        let had_store = existing_install
            || s.file
                .as_ref()
                .is_some_and(|f| path_exists_or_unreadable(f))
            || record.is_some();
        // Unknown or invalid stored values are dropped, never trusted.
        for (k, v) in loaded {
            if DEFS
                .iter()
                .find(|d| d.key == k)
                .is_some_and(|d| validate(d, &v).is_ok())
            {
                s.values.insert(k, v);
            }
        }
        // The approved record comes from the store alone, never from the config file: a
        // missing or damaged store means the defaults, and the file is held against them. A
        // store from before the record existed (it holds values, no record) adopts the
        // consent values it already stores, once.
        s.consent = match record {
            Some(c) => crate::consent::Consent::from_store(&c, had_store),
            None => crate::consent::Consent::adopting(&s.values, had_store),
        };
        // Consent is the effective value when an older store had no explicit setting. Pin it
        // in the shared value map so `get` and runtime authorization cannot fall through to a
        // newer default after restart.
        if let Some(v) = s.consent.approved.get("mcp.grant") {
            s.values.insert("mcp.grant".into(), v.clone());
        }
        s
    }

    /// The value a client sees and where it comes from.
    pub fn get_for(&self, key: &str, client: Option<&str>) -> Option<(Value, &'static str)> {
        let d = DEFS.iter().find(|d| d.key == key)?;
        if let Some(v) = client
            .and_then(|c| self.per_client.get(c))
            .and_then(|m| m.get(key))
        {
            return Some((v.clone(), "client"));
        }
        Some(
            match self.values.get(key).or_else(|| {
                if key == "mcp.grant" {
                    self.consent.approved.get(key)
                } else {
                    None
                }
            }) {
                Some(v) => (v.clone(), "shared"),
                None => ((d.default)(), "default"),
            },
        )
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        let d = DEFS.iter().find(|d| d.key == key)?;
        Some(
            self.values
                .get(key)
                .cloned()
                .or_else(|| {
                    if key == "mcp.grant" {
                        self.consent.approved.get(key).cloned()
                    } else {
                        None
                    }
                })
                .unwrap_or_else(d.default),
        )
    }

    /// Records a change for the writer and returns its number (`Runtime::flush_settings` writes
    /// the file outside this lock and returns when a write covers it); a failed write is kept in
    /// `store.write_error` (see `core.health`) and the value stays in memory. 0 when nothing
    /// will be written: no file, or the store is frozen (the change is noted as dropped).
    pub(crate) fn save(&mut self) -> u64 {
        if self.file.is_none() {
            return 0;
        }
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            return 0;
        }
        self.dirty.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    /// The copy step of a write, called under the lock (see `Store::snapshot`).
    pub(crate) fn snapshot(&mut self) -> crate::store_writer::Snap {
        use crate::store_writer::Snap;
        let seq = self.dirty.load(std::sync::atomic::Ordering::SeqCst);
        let Some(f) = self.file.clone() else {
            return Snap::Skip { seq };
        };
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            return Snap::Skip { seq };
        }
        let mut stored = self.values.clone();
        if self.consent.initialised {
            stored.insert(
                crate::consent::STORE_KEY.to_owned(),
                self.consent.to_store(),
            );
        }
        match crate::store_schema::encode(STORE_SCHEMA, &stored) {
            Ok(bytes) => Snap::Write {
                seq,
                file: f,
                bytes,
            },
            Err(e) => Snap::Fail(e),
        }
    }
}

#[derive(Deserialize)]
struct Key {
    key: String,
    client: Option<String>,
    /// Adds the row's `presentation` object.
    #[serde(default)]
    presentation: bool,
}
#[derive(Deserialize)]
struct Set {
    key: String,
    value: Value,
    client: Option<String>,
    #[serde(default)]
    config: bool,
}
#[derive(Deserialize, Default)]
struct Query {
    query: Option<String>,
    /// Matches the key's first part (`ui`, `term`, `timeline`), not `presentation.section`, which
    /// is the window's section.
    section: Option<String>,
    scope: Option<String>,
    #[serde(default)]
    changed: bool,
    client: Option<String>,
    /// Adds each row's `presentation` object (the window's section, label, help and control).
    #[serde(default)]
    presentation: bool,
    #[serde(default)]
    /// Skip this many matching rows, then return at most `limit`. There is no total or cursor:
    /// a page shorter than `limit` is the last. Not needed for size (the whole presented list is
    /// about 75 KB, well inside a listing reply).
    offset: usize,
    limit: Option<usize>,
}
#[derive(Deserialize, Default)]
struct Reset {
    key: Option<String>,
    section: Option<String>,
    #[serde(default)]
    all: bool,
    client: Option<String>,
    #[serde(default)]
    config: bool,
    #[serde(default)]
    confirm: bool,
}

fn client_ok(c: &str) -> bool {
    !c.is_empty() && c.len() <= 64 && !c.chars().any(char::is_control)
}

fn row(d: &Def, s: &Settings, client: Option<&str>, presentation: bool) -> Value {
    let (value, source) = s.get_for(d.key, client).unwrap_or((json!(null), "default"));
    let section = d.key.split('.').next().unwrap_or("");
    let mut v = json!({"key": d.key, "value": value, "default": (d.default)(), "description": d.description,
        "section": section, "scope": scope_of(d.key), "source": source, "portable": scope_of(d.key) == "client",
        "changed": value != (d.default)(), "deep_link": format!("settings:{}", d.key),
        "type": match d.kind { Kind::Bool => json!("bool"), Kind::Int(a, b) => json!({"int": [a, b]}), Kind::Text | Kind::Color | Kind::ColorPalette => json!("text"), Kind::Choice(c) => json!({"choice": c}) }});
    v["allowed"] = json!(allowed_text(d));
    v["example"] = json!(example_toml(d));
    if presentation {
        v["presentation"] = crate::settings_meta::presentation(d);
    }
    v
}

/// What a setting accepts, in a sentence an agent or a person can read without the code.
fn allowed_text(d: &Def) -> String {
    match d.kind {
        Kind::Bool => "true or false".to_owned(),
        Kind::Int(lo, hi) => format!("a whole number from {lo} to {hi}"),
        Kind::Choice(c) => format!("one of: {}", c.join(", ")),
        Kind::Color => "a colour as #RRGGBB, or empty for the default".to_owned(),
        Kind::ColorPalette => "four colours as #RRGGBB, separated by commas".to_owned(),
        Kind::Text => "text (see the description for its format)".to_owned(),
    }
}

/// A line of the config file that sets the key, valid for its type: a choice or switch shows a
/// value other than the default, so the example also shows what else is allowed.
fn example_toml(d: &Def) -> String {
    let default = (d.default)();
    let value = match d.kind {
        Kind::Bool => json!(!default.as_bool().unwrap_or(false)),
        Kind::Choice(c) => json!(c.iter().find(|v| default != **v).or(c.first()).copied()),
        Kind::Color if default == "" => json!("#2f6bff"),
        _ => default,
    };
    let (table, name) = d.key.split_once('.').unwrap_or(("", d.key));
    // JSON text of a string, number or bool is valid TOML; no setting holds anything else.
    format!("[{table}]\n{name} = {value}")
}

/// The row without its presentation, which reads the machine (shells, sounds, browsers) and so
/// is added after the settings lock is released and only for the rows a reply returns.
fn bare_row(d: &Def, s: &Settings, client: Option<&str>) -> Value {
    row(d, s, client, false)
}

fn self_get(st: &Settings, key: &str) -> Value {
    st.get(key).unwrap_or(Value::Null)
}

fn portable_key<'a>(
    key: &'a str,
    client: Option<&str>,
) -> Result<(&'a str, &'a str), crate::proto::ErrorBody> {
    if client.is_some() || scope_of(key) != "client" {
        return Err(err(
            "invalid_params",
            "config:true saves a visual setting for all clients; omit client",
        ));
    }
    key.split_once('.')
        .ok_or_else(|| err("invalid_params", "expected a setting with a TOML section"))
}

impl Runtime {
    /// For `privacy.delete {what:["settings"]}`, which resets every stored value: each consent
    /// key with a stored value is checked as `settings.reset` would, before anything is deleted.
    pub(crate) fn require_consent_for_stored_settings(
        &self,
    ) -> Result<(), crate::proto::ErrorBody> {
        let stored: Vec<String> = self.settings.locked().values.keys().cloned().collect();
        stored.iter().try_for_each(|k| require_consent(k))
    }

    pub(crate) fn settings_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "settings.list" => {
                let q: Query = params(p)?;
                if let Some(c) = &q.client
                    && !client_ok(c)
                {
                    return Err(err(
                        "invalid_params",
                        "client is 1..64 characters without controls",
                    ));
                }
                if q.scope
                    .as_deref()
                    .is_some_and(|s| !matches!(s, "client" | "shared"))
                {
                    return Err(err("invalid_params", "scope is client or shared"));
                }
                let s = self.settings.locked();
                let mut rows: Vec<(usize, Value, &'static Def)> = DEFS
                    .iter()
                    .filter(|d| {
                        q.section
                            .as_deref()
                            .is_none_or(|x| d.key.split('.').next() == Some(x))
                    })
                    .filter(|d| q.scope.as_deref().is_none_or(|x| scope_of(d.key) == x))
                    .filter_map(|d| {
                        let query = q.query.as_deref().unwrap_or("");
                        let (label, help) = crate::settings_meta::search_text(d);
                        // Free text matches only as words or substrings: a loose
                        // letters-in-order match on a long sentence finds almost everything.
                        // Colour and color are one word, as are their derived forms.
                        let fold = |s: &str| s.to_lowercase().replace("colour", "color");
                        let query = fold(query);
                        let strict = |text: &str, bonus: usize| {
                            crate::schema::rank(&fold(text), &query)
                                .filter(|r| *r < 1000)
                                .map(|r| r + bonus)
                        };
                        let rank = strict(d.key, 0)
                            .or_else(|| strict(&label, 5))
                            .or_else(|| strict(help, 20))
                            .or_else(|| strict(d.description, 20))?;
                        let v = bare_row(d, &s, q.client.as_deref());
                        (!q.changed || v["changed"] == true).then_some((rank, v, d))
                    })
                    .collect();
                drop(s);
                if q.query.is_some() {
                    rows.sort_by_key(|r| r.0);
                }
                Ok(json!(
                    rows.into_iter()
                        .skip(q.offset)
                        .take(q.limit.unwrap_or(usize::MAX))
                        .map(|(_, mut v, d)| {
                            if q.presentation {
                                v["presentation"] = crate::settings_meta::presentation(d);
                            }
                            v
                        })
                        .collect::<Vec<_>>()
                ))
            }
            "font.resolve" => {
                // One answer for "which font does the terminal use": the user's own setting wins,
                // then the terminal config they already use (Ghostty), then documented defaults.
                let st = self.settings.locked();
                let explicit = |k: &str| st.values.get(k).cloned();
                let list = |v: &str| -> Vec<String> {
                    v.split(',')
                        .map(|x| x.trim().trim_matches('"').to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                };
                let cfg = crate::system_theme::ghostty_font_settings();
                let (families, family_source) = match explicit("term.font_family")
                    .and_then(|v| v.as_str().map(str::to_owned))
                {
                    Some(f) if !f.trim().is_empty() && f != "monospace" && f != "auto" => {
                        (list(&f), "settings")
                    }
                    _ if !cfg.families.is_empty() => (cfg.families.clone(), "terminal-config"),
                    _ => (vec![], "default"),
                };
                let fallbacks = list(self_get(&st, "term.font_fallbacks").as_str().unwrap_or(""));
                let (size, size_source) = match explicit("term.font_size").and_then(|v| v.as_f64())
                {
                    Some(n) => (n, "settings"),
                    None => match cfg.size {
                        Some(n) => (n as f64, "terminal-config"),
                        None => (
                            self_get(&st, "term.font_size").as_f64().unwrap_or(14.0),
                            "default",
                        ),
                    },
                };
                Ok(
                    json!({"families": families, "fallbacks": fallbacks, "size": size,
                    "adjust_cell_height": cfg.adjust_cell_height, "thicken": cfg.font_thicken,
                    "source": {"family": family_source, "size": size_source}}),
                )
            }
            "settings.get" => {
                let a: Key = params(p)?;
                let s = self.settings.locked();
                let d = DEFS
                    .iter()
                    .find(|d| d.key == a.key)
                    .ok_or_else(|| err("not_found", format!("no setting {}", a.key)))?;
                let mut v = bare_row(d, &s, a.client.as_deref());
                drop(s);
                if a.presentation {
                    v["presentation"] = crate::settings_meta::presentation(d);
                }
                v["key"] = json!(a.key);
                Ok(v)
            }
            "settings.set" => {
                let a: Set = params(p)?;
                let d = DEFS
                    .iter()
                    .find(|d| d.key == a.key)
                    .ok_or_else(|| err("not_found", format!("no setting {}", a.key)))?;
                validate(d, &a.value).map_err(|e| err("invalid_params", e))?;
                // Consent switches are a person's: a caller without `approve` (every profile and
                // token) cannot turn one on, whatever else it may do to settings.
                require_consent(d.key)?;
                let _config_gate = a.config.then(crate::userconfig_edit::gate);
                let seq = {
                    let mut s = self.settings.locked();
                    crate::runtime::refuse_if_handed_off(&s.store.frozen)?;
                    if a.config {
                        // Portable settings are global. Keep the settings lock through the edit
                        // so handoff cannot freeze the store before the live value is applied.
                        let (section, key) = portable_key(d.key, a.client.as_deref())?;
                        self.edit_toml(
                            section,
                            &[(key, Some(crate::userconfig_edit::setting_value(&a.value)?))],
                        )?;
                    }
                    match &a.client {
                        Some(c) => {
                            if scope_of(d.key) != "client" {
                                return Err(err(
                                    "invalid_params",
                                    format!(
                                        "{} is shared by every client; omit client to change it",
                                        d.key
                                    ),
                                ));
                            }
                            if !client_ok(c) {
                                return Err(err(
                                    "invalid_params",
                                    "client is 1..64 characters without controls",
                                ));
                            }
                            if !s.per_client.contains_key(c) && s.per_client.len() >= MAX_CLIENTS {
                                return Err(err(
                                    "busy",
                                    "too many clients with their own settings",
                                ));
                            }
                            s.per_client
                                .entry(c.clone())
                                .or_default()
                                .insert(a.key.clone(), a.value.clone());
                            0
                        }
                        None => {
                            s.values.insert(a.key.clone(), a.value.clone());
                            // A person's own change is the new approved value.
                            s.consent.approve(d.key, &a.value);
                            s.save()
                        }
                    }
                };
                // The reply follows a write that covers this change (see `store_writer`).
                self.acknowledge_settings(seq)?;
                self.emit(
                    "settings.changed",
                    json!({"key": a.key, "value": a.value, "scope": scope_of(&a.key), "client": a.client}),
                );
                if is_consent_key(&a.key) {
                    self.consent_settle();
                }
                // Turning the opt-in off stops what opted-in adapters started, now (F09).
                if a.key == "mcp.grant" {
                    self.opt_in_changed();
                }
                Ok(Value::Null)
            }
            "settings.reset" => {
                let a: Reset = params(p)?;
                let keys: Vec<&'static str> = match (&a.key, &a.section, a.all) {
                    (Some(k), None, false) => vec![
                        DEFS.iter()
                            .find(|d| d.key == *k)
                            .ok_or_else(|| err("not_found", format!("no setting {k}")))?
                            .key,
                    ],
                    (None, Some(sec), false) => {
                        let v: Vec<_> = DEFS
                            .iter()
                            .filter(|d| d.key.split('.').next() == Some(sec.as_str()))
                            .map(|d| d.key)
                            .collect();
                        if v.is_empty() {
                            return Err(err("not_found", format!("no settings section {sec}")));
                        }
                        v
                    }
                    (None, None, true) => DEFS.iter().map(|d| d.key).collect(),
                    _ => {
                        return Err(err(
                            "invalid_params",
                            "give exactly one of key, section or all",
                        ));
                    }
                };
                for k in &keys {
                    require_consent(k)?;
                }
                if keys.len() > 1 && !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        format!(
                            "this resets {} settings; repeat with confirm:true",
                            keys.len()
                        ),
                    ));
                }
                let _config_gate = if a.config {
                    let [full_key] = keys.as_slice() else {
                        return Err(err(
                            "invalid_params",
                            "config:true resets one visual setting at a time",
                        ));
                    };
                    let (section, key) = portable_key(full_key, a.client.as_deref())?;
                    let gate = crate::userconfig_edit::gate();
                    crate::runtime::refuse_if_handed_off(&self.settings.locked().store.frozen)?;
                    self.edit_toml(section, &[(key, None)])?;
                    Some(gate)
                } else {
                    None
                };
                let seq = {
                    let mut s = self.settings.locked();
                    crate::runtime::refuse_if_handed_off(&s.store.frozen)?;
                    for k in &keys {
                        match &a.client {
                            Some(c) => {
                                if let Some(m) = s.per_client.get_mut(c) {
                                    m.remove(*k);
                                }
                            }
                            None => {
                                s.values.remove(*k);
                                if let Some(d) = DEFS.iter().find(|d| d.key == *k) {
                                    s.consent.approve(k, &(d.default)());
                                }
                            }
                        }
                    }
                    if a.client.is_none() { s.save() } else { 0 }
                };
                self.acknowledge_settings(seq)?;
                for k in &keys {
                    self.emit(
                        "settings.changed",
                        json!({"key": k, "reset": true, "client": a.client}),
                    );
                }
                if keys.iter().any(|k| is_consent_key(k)) {
                    self.consent_settle();
                }
                if keys.contains(&"mcp.grant") {
                    self.opt_in_changed();
                }
                Ok(json!({"reset": keys}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
