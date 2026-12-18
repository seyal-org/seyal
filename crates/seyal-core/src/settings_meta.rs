//! Presentation metadata for the settings registry: which section a setting belongs to, its label,
//! plain help text, the control that edits it and labels for its options. It is additive data for
//! `settings.list` and `settings.get` so every client (the Term settings window, a web or mobile
//! client, an agent) draws the same sections and wording. `settings::DEFS` stays the one list of
//! settings; a setting with no entry here lands in Advanced with a label made from its key and its
//! registry description as help, so a new setting is visible without touching this file.

use serde_json::{Value, json};

use crate::settings::{Def, Kind};

/// How a client edits a setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Control {
    Toggle,
    Segmented,
    /// A few choices shown as visual tiles.
    Tiles,
    /// A closed list of choices (presets, or values the client discovers: see `Meta::source`).
    Select,
    /// A number on a track with its range.
    Slider,
    /// One colour, or a set of colours.
    Swatch,
    /// One colour with a colour well and a way back to the default.
    ColorWell,
    /// A searchable list of installed monospaced fonts.
    Font,
    /// A comma separated list shown as removable chips.
    Chips,
    /// A key chord recorded by pressing it.
    Record,
    /// A file chosen from disk.
    File,
    Text,
    /// A record the program writes (shown as text, never edited).
    ReadOnly,
}

impl Control {
    fn name(self) -> &'static str {
        match self {
            Control::Toggle => "toggle",
            Control::Segmented => "segmented",
            Control::Tiles => "tiles",
            Control::Select => "select",
            Control::Slider => "slider",
            Control::Swatch => "swatch",
            Control::ColorWell => "colorwell",
            Control::Font => "font",
            Control::Chips => "chips",
            Control::Record => "record",
            Control::File => "file",
            Control::Text => "text",
            Control::ReadOnly => "readonly",
        }
    }
}

/// Sections in window order: (id, label, summary, cluster). Clients separate clusters in their
/// navigator. Every setting belongs to exactly one section; `advanced` ends the list.
pub(crate) const SECTIONS: &[(&str, &str, &str, u8)] = &[
    ("general", "General", "Start-up, closing and updates", 0),
    ("interface", "Interface", "The chrome around your terminal", 1),
    ("themes", "Themes", "Colour for the window and the terminal", 1),
    ("terminal", "Terminal", "Text, cursor and paste", 1),
    ("workspaces", "Workspaces", "How splits and new panes behave", 2),
    ("shortcuts", "Shortcuts", "Key bindings and sequences", 2),
    ("agents", "Agents", "Agents, tools and the agent browser", 3),
    ("notifications", "Notifications", "Alerts, toasts and sounds", 3),
    ("privacy", "Privacy", "Recording and what leaves this machine", 4),
    ("advanced", "Advanced", "Limits, tuning and the configuration file", 4),
];

/// Settings shown together as one row: (id, label, help).
pub(crate) const GROUPS: &[(&str, &str, &str)] = &[(
    "status_colours",
    "Status colours",
    "Each state also has a word and a shape, so colour is never the only signal.",
)];

/// Where a client finds the choices of a list that depends on the machine, by name.
#[cfg(test)]
pub(crate) const SOURCES: &[&str] = &["shells", "sounds", "browsers"];

/// The card of settings that only the config file sets (Advanced page).
pub(crate) const CONFIG_CARD: &str = "Configuration file only";

struct Meta {
    key: &'static str,
    section: &'static str,
    /// The titled card of rows the setting sits in on its page.
    card: &'static str,
    label: &'static str,
    help: &'static str,
    /// `None`: derived from the setting's type.
    control: Option<Control>,
    /// `(value, label)`; empty: every choice is labelled from its value.
    options: &'static [(&'static str, &'static str)],
    unit: &'static str,
    /// Set in the config file only: a template, list or routing detail with no good control.
    /// Clients show it under Advanced with a button that reveals the key; the setting stays
    /// searchable, settable with `settings.set` and documented.
    file_only: bool,
    group: &'static str,
    /// What turning a consent setting on means, in plain words; a client shows it before asking.
    consequence: &'static str,
    /// A named list the client fills from the machine (see `SOURCES`).
    source: &'static str,
    /// The setting only matters while another setting has one of these values: `(key, values)`.
    /// Clients hide it otherwise.
    applies_when: Option<(&'static str, &'static [&'static str])>,
}

const fn m(
    key: &'static str,
    section: &'static str,
    card: &'static str,
    label: &'static str,
    help: &'static str,
) -> Meta {
    Meta {
        key,
        section,
        card,
        label,
        help,
        control: None,
        options: &[],
        unit: "",
        file_only: false,
        group: "",
        consequence: "",
        source: "",
        applies_when: None,
    }
}

impl Meta {
    const fn c(mut self, c: Control) -> Self {
        self.control = Some(c);
        self
    }
    const fn o(mut self, o: &'static [(&'static str, &'static str)]) -> Self {
        self.options = o;
        self
    }
    const fn u(mut self, u: &'static str) -> Self {
        self.unit = u;
        self
    }
    const fn f(mut self) -> Self {
        self.file_only = true;
        self
    }
    const fn x(mut self, x: &'static str) -> Self {
        self.consequence = x;
        self
    }
    const fn g(mut self, g: &'static str) -> Self {
        self.group = g;
        self
    }
    const fn when(mut self, key: &'static str, values: &'static [&'static str]) -> Self {
        self.applies_when = Some((key, values));
        self
    }
    const fn src(mut self, s: &'static str) -> Self {
        self.source = s;
        self
    }
}

const BYTES_SCROLLBACK: &[(&str, &str)] = &[
    ("1000000", "1 MB"),
    ("10000000", "10 MB"),
    ("100000000", "100 MB"),
    ("1000000000", "1 GB"),
];
const BYTES_PANE: &[(&str, &str)] = &[
    ("1048576", "1 MB"),
    ("4194304", "4 MB"),
    ("16777216", "16 MB"),
    ("67108864", "64 MB"),
];
const BYTES_TOTAL: &[(&str, &str)] = &[
    ("8388608", "8 MB"),
    ("33554432", "32 MB"),
    ("134217728", "128 MB"),
    ("536870912", "512 MB"),
];

const APPEARANCE: &[(&str, &str)] = &[("system", "Auto"), ("light", "Light"), ("dark", "Dark")];
const LIGHT_PALETTE: &[(&str, &str)] = &[("light", "Porcelain"), ("sand", "Sand")];
const DARK_PALETTE: &[(&str, &str)] = &[("graphite", "Graphite"), ("aurora", "Aurora")];
const SIGNALS: &[(&str, &str)] = &[("classic", "Classic"), ("quiet", "Quiet"), ("full", "Full")];
const HISTORY_AGE: &[(&str, &str)] = &[
    ("15", "15 minutes"),
    ("60", "1 hour"),
    ("360", "6 hours"),
    ("1440", "24 hours"),
];
const THEME: &[(&str, &str)] = &[
    ("auto", "Match the app theme"),
    ("dark", "Always dark"),
    ("light", "Always light"),
    ("shell", "Terminal engine defaults"),
];
const CHANNEL: &[(&str, &str)] = &[
    ("in_app", "In the app"),
    ("system", "System notification"),
    ("outer", "Outer terminal"),
    ("off", "Off"),
];
/// `workspaces` is the older name of `tabs` and is not offered; a file that still says it keeps working.
const SIDEBAR_MODE: &[(&str, &str)] = &[
    ("tabs", "Tabs only"),
    ("panes", "Tabs and panes"),
];
/// `collapsed` is the stored name of the compact rail; configuration files keep working.
const SIDEBAR_STATE: &[(&str, &str)] = &[
    ("hidden", "Hidden"),
    ("collapsed", "Compact"),
    ("expanded", "Full"),
];
const TAB_PLACEMENT: &[(&str, &str)] = &[("sidebar", "Sidebar"), ("titlebar", "Title bar")];

/// Settings with presentation. Order within a section is table order.
const META: &[Meta] = &[
    // general: Startup
    m("core.restore", "general", "Startup", "Restore layout on start", "When Seyal's background service starts, recreate the saved layout with fresh shells.").o(&[("on", "On"), ("off", "Off")]),
    m("shell.program", "general", "Startup", "Shell", "Program to start in new panes. Empty uses your login shell.").c(Control::Select).src("shells"),
    // general: Closing
    m("confirm.pane", "general", "Closing", "Ask before closing a pane", "Ask before closing a pane that is running a program. An idle pane closes at once and can be reopened for a while."),
    m("confirm.tab", "general", "Closing", "Ask before closing a tab", "Ask before closing an idle tab."),
    m("confirm.workspace", "general", "Closing", "Ask before closing a workspace", "Ask before closing an idle workspace."),
    m("mux.last_tab_behavior", "general", "Closing", "When the last tab closes", "Keep an empty workspace, or end its session.").o(&[("keep_empty", "Keep it empty"), ("close_session", "Close the session")]),
    m("mux.undo_close_secs", "general", "Closing", "Undo close for", "How long a closed pane's session is kept so you can reopen it.").u("s"),
    m("quit.behavior", "general", "Closing", "When you close or quit Seyal", "What closing the window or quitting does while programs or agents are running. Ask lists them first. Stop everything still asks while an agent is working or needs you.").o(&[("ask", "Ask"), ("keep", "Keep running"), ("stop", "Stop everything")]),
    // general: Menu bar
    m("ui.status_item", "general", "Menu bar", "Show Seyal in the menu bar", "On macOS, an icon in the menu bar lists the agents and notices and brings the window back. It shows a count when something needs you."),
    // general: Updates
    m("update.auto_check", "general", "Updates", "Check for updates", "Once a day, ask the release address whether a newer Seyal exists. It sends nothing else.").x("Once a day Seyal contacts the release address to ask whether a newer version exists. It sends nothing else. Turn it off to stop."),
    m("update.last_check_status", "general", "Updates", "Last update check", "Date of the latest automatic update check. A record, not a preference.").c(Control::ReadOnly),
    // interface: Sidebar
    m("ui.sidebar", "interface", "Sidebar", "Sidebar", "Show the sidebar in full, as a compact rail, or hide it. It always lists agents and background processes.").o(SIDEBAR_STATE),
    m("ui.tabs", "interface", "Sidebar", "Tab placement", "Where the active workspace's tabs are listed. They are in the title bar whenever the sidebar is hidden or does not fit.").o(TAB_PLACEMENT).c(Control::Segmented),
    m("ui.sidebar_mode", "interface", "Sidebar", "Sidebar depth", "Whether the sidebar lists the active tab's panes under it.").o(SIDEBAR_MODE).c(Control::Tiles).when("ui.tabs", &["sidebar"]),
    m("ui.right_panel_width", "interface", "Sidebar", "Right panel width", "Width of the right panel.").u("points"),
    m("ui.sidebar_width", "interface", "Sidebar", "Sidebar width", "Width of the expanded sidebar.").u("cells"),
    m("ui.sidebar_padding", "interface", "Sidebar", "Sidebar padding", "Space at the sides of the sidebar rows.").u("pt"),
    m("ui.sidebar_spacing", "interface", "Sidebar", "Sidebar row spacing", "Space between sidebar rows.").u("pt"),
    m("ui.right_panel", "interface", "Sidebar", "Right panel", "Changed files and diff, the folder, or agent and background activity. Closed until you open it; Auto shows it while the pane has an agent or its repository has changes."),
    m("ui.agents_height", "interface", "Sidebar", "Agents section height", "Height of the Agents & processes section under the tabs. Drag its divider to change it.").u("pt"),
    m("ui.agents_collapsed", "interface", "Sidebar", "Fold Agents & processes", "Fold the Agents & processes section to its header."),
    // interface: Pane header
    m("ui.show_pane_header", "interface", "Pane header", "Show pane headers", "Show each pane's header and its controls."),
    m("ui.pane_header", "interface", "Pane header", "Pane header detail", "How much each pane header shows.").c(Control::Tiles),
    m("ui.show_pane_cwd", "interface", "Pane header", "Show folder in pane details", "Show the working directory in pane details."),
    m("ui.show_process", "interface", "Pane header", "Show running program", "Show the name of the program running in a pane."),
    m("ui.show_process_icon", "interface", "Pane header", "Show program icon", "Show a coloured tile with a glyph for the program on sidebar rows, the rail and pane headers."),
    m("ui.process_icons_context", "interface", "Pane header", "Icon follows the folder", "Give a shell at its prompt the tile of the project it is in (Rust, Node, Python, git and so on), found from marker files in the folder or the ones above it."),
    m("ui.show_pane_status", "interface", "Pane header", "Show agent status", "Show verified agent status in pane headers."),
    m("ui.pane_signals", "interface", "Pane header", "Pane signals", "How a pane shows that an agent needs you or failed. Classic: header status only. Quiet: also marks the pane. Full: adds a ring and motion while the window is focused.").o(SIGNALS),
    // interface: Panes
    m("ui.pane_radius", "interface", "Panes", "Pane corner radius", "Roundness of pane corners.").u("pt"),
    m("ui.pane_gap", "interface", "Panes", "Pane gap", "Space between split panes.").u("pt"),
    m("ui.pane_padding", "interface", "Panes", "Pane padding", "Space between a pane's side edges and its text. The bottom keeps 4 less.").u("pt"),
    m("ui.window_inset", "interface", "Panes", "Window margin", "Margin around the panes so rounded window corners do not clip them. 0 turns it off.").u("pt"),
    m("ui.border_width", "interface", "Panes", "Border width", "Thickness of pane and sidebar borders.").u("pt"),
    m("ui.corner_radius", "interface", "Panes", "Control corner radius", "Roundness of selections and controls.").u("pt"),
    m("ui.font", "interface", "Panes", "Interface font", "The font for menus, labels and tabs: system (the platform interface face), or family names separated by commas, the first installed one used.").c(Control::Font),
    m("ui.text_size", "interface", "Panes", "Interface text size", "Size of sidebar, tabs and dialogs. Does not change terminal text.").u("pt"),
    // interface: Motion
    m("term.animations", "interface", "Motion", "Animations", "Animate panes and popovers."),
    m("term.reduced_motion", "interface", "Motion", "Reduce motion", "Turn animations off. Seyal also follows the system setting."),
    // interface: Gestures and pointer
    m("ui.swipe", "interface", "Gestures and pointer", "Trackpad swipe", "What a horizontal swipe does.").o(&[("off", "Nothing"), ("sidebar", "Toggle sidebar"), ("tabs", "Switch tabs")]),
    m("ui.pinch_zoom", "interface", "Gestures and pointer", "Pinch to zoom text", "Pinch gestures change the terminal font size."),
    m("term.focus_follows_pointer", "interface", "Gestures and pointer", "Focus follows pointer", "Focus the pane under the pointer when it moves."),
    m("ui.shortcut_hints", "interface", "Gestures and pointer", "Shortcut hints", "Hold the command key to show each shortcut on its tab, workspace or button."),
    m("ui.shortcut_hints_delay_ms", "interface", "Gestures and pointer", "Hint delay", "How long to hold the command key before the hints show.").u("ms"),
    m("ui.tab_hover_delay_ms", "interface", "Gestures and pointer", "Tab preview delay", "How long to rest on a tab before a card lists its panes.").u("ms"),
    // themes: Appearance
    m("ui.appearance", "themes", "Appearance", "Appearance", "Follow the system, or always use light or dark chrome. The terminal palette is chosen separately.").o(APPEARANCE),
    // themes: Finish (both palettes sit in one card, with a swatch preview per finish)
    m("ui.light_palette", "themes", "Finish", "Light finish", "The finish of the window chrome (sidebar, tabs, pane cards and sheets) in light appearance.").o(LIGHT_PALETTE).c(Control::Tiles),
    m("ui.dark_palette", "themes", "Finish", "Dark finish", "The finish of the window chrome in dark appearance. The terminal's own colours are chosen separately.").o(DARK_PALETTE).c(Control::Tiles),
    // themes: Imported themes
    m("term.theme_file", "themes", "Imported themes", "Theme file", "Path to a colour theme file in a format Seyal can import.").c(Control::File),
    // themes: Accent and workspace colours
    m("ui.accent", "themes", "Accent and workspace colours", "Accent colour", "Highlight colour for selection and focus. Empty uses the palette's own accent.").c(Control::ColorWell),
    m("ui.workspace_colors", "themes", "Accent and workspace colours", "Workspace colours", "Used on tab stripes, focus outlines and the sidebar only. Status colours never use these."),
    // themes: Status colours
    m("ui.status_working", "themes", "Status colours", "Working", "Colour for verified agent activity.").g("status_colours"),
    m("ui.status_waiting", "themes", "Status colours", "Needs you", "Colour for an agent waiting for input or approval.").g("status_colours"),
    m("ui.status_running", "themes", "Status colours", "Done", "Colour for a running command or a successful finish.").g("status_colours"),
    m("ui.status_failed", "themes", "Status colours", "Failed", "Colour for a verified failure.").g("status_colours"),
    m("ui.status_idle", "themes", "Status colours", "Idle", "Colour for a verified idle agent.").g("status_colours"),
    // terminal: Font
    m("term.font_family", "terminal", "Font", "Terminal font", "The font used inside every pane. Needs a monospaced font.").c(Control::Font),
    m("term.font_size", "terminal", "Font", "Terminal font size", "Size of terminal text.").u("pt"),
    m("term.line_height", "terminal", "Font", "Line height", "Row height as a percentage of the font's own.").u("%"),
    m("term.font_style", "terminal", "Font", "Font style", "Normal or italic terminal text."),
    m("term.font_fallbacks", "terminal", "Font", "Backup fonts", "Fonts to try, in order, when the terminal font is missing or lacks a character. Separate them with commas.").c(Control::Chips),
    m("term.font_ligatures", "terminal", "Font", "Ligatures", "Join characters such as -> into one symbol when the font supports it."),
    // terminal: Colours
    m("term.theme", "terminal", "Colours", "Terminal colours", "Which colours the terminal uses, independent of the window appearance.").o(THEME).c(Control::Select),
    // terminal: Cursor
    m("term.cursor_style", "terminal", "Cursor", "Cursor shape", "Shape of the text cursor."),
    m("term.cursor_blink", "terminal", "Cursor", "Blinking cursor", "Blink the text cursor."),
    // terminal: Scrollback
    m("term.scrollback_bytes", "terminal", "Scrollback", "Scrollback memory per pane", "How much earlier output each pane keeps so you can scroll back. When it is full, the oldest lines are dropped. Typical: about 10 MB.").c(Control::Select).o(BYTES_SCROLLBACK),
    // terminal: Selection and paste
    m("term.copy_on_release", "terminal", "Selection and paste", "Copy on select", "Copy the selection to the clipboard as soon as you release the pointer."),
    m("term.paste_warning", "terminal", "Selection and paste", "Warn before risky paste", "Ask before pasting several lines or control characters.").o(&[("unsafe", "When risky"), ("never", "Never")]),
    m("terminal.image_paste", "terminal", "Selection and paste", "Paste images", "How an image on the clipboard is pasted into a pane.").c(Control::Select),
    m("terminal.click_to_move_cursor", "terminal", "Selection and paste", "Click to move the cursor", "A plain click on the shell's command line moves the text cursor there."),
    // terminal: Shell integration
    m("terminal.shell_integration", "terminal", "Shell integration", "Shell integration", "Let zsh, bash and fish report prompts and command results. Needed for command status."),
    // workspaces: New panes
    m("mux.cwd_inherit", "workspaces", "New panes", "New pane folder", "Where a new split or tab starts: your shell's default, or the folder of the pane it came from.").o(&[("none", "Shell default"), ("source", "Same as the source pane")]),
    // workspaces: Splits
    m("layout.autobalance", "workspaces", "Splits", "Keep splits even", "Share space equally after a split, close or move."),
    m("mux.minimum_pane_cells", "workspaces", "Splits", "Smallest pane size", "A pane cannot be resized below this many columns and rows. Typical: 8.").u("cells"),
    m("mux.drop_preview_delay_ms", "workspaces", "Splits", "Drop preview delay", "How long a dragged pane rests over a spot before Seyal shows where it would land. Typical: 150 ms.").u("ms"),
    // workspaces: Zoom
    m("mux.zoom_focus", "workspaces", "Zoom", "Focus while zoomed", "What focusing another pane does while one is zoomed.").c(Control::Select),
    // shortcuts: Sequences
    m("keys.prefix", "shortcuts", "Sequences", "Sequence prefix", "Chord that starts a key sequence. Record one here; the config file can list several.").c(Control::Record),
    m("keys.sequence_timeout_ms", "shortcuts", "Sequences", "Sequence timeout", "How long a started sequence waits for its next key.").u("ms"),
    m("keys.repeat_ms", "shortcuts", "Sequences", "Repeat window", "How long a repeatable binding stays armed after it ran. 0 never repeats.").u("ms"),
    // shortcuts: Command palette
    m("palette.keep_advanced", "shortcuts", "Command palette", "Keep advanced commands visible", "Keep advanced commands in the command palette when you open it again."),
    // agents: Detection and placement
    m("agents.autodetect", "agents", "Detection and placement", "Detect agents automatically", "Notice agents you start in a pane by the program's name."),
    m("agents.auto_tab_cap", "agents", "Detection and placement", "Panes per tab for new agents", "New agents split the pane until the tab holds this many, then open a tab. 0 never opens one for that reason."),
    m("agents.auto_scheme", "agents", "Detection and placement", "Where new agents split", "Split the longer side of the focused pane, or follow the tab's own scheme.").o(&[("longest_side", "Longer side"), ("tab", "Tab scheme")]),
    // agents: Limits for tools inside a pane
    m("agents.spawn_max_children", "agents", "Limits for tools inside a pane", "Panes an agent may start", "Most panes a tool inside a pane may start below it. More needs your approval."),
    m("agents.spawn_max_depth", "agents", "Limits for tools inside a pane", "Agent nesting depth", "Deepest spawn tree a tool may create. Deeper needs your approval."),
    m("agent.human_grace_secs", "agents", "Limits for tools inside a pane", "Wait after you type", "Automation waits this long after you last typed.").u("s"),
    // agents: Tool server
    m("mcp.grant", "agents", "Tool server", "Let agents use Seyal's tools", "Allow the tool server to offer agents Seyal's actions. Off, agents cannot drive Seyal.").x("Agent tools you connect to Seyal's tool server can then use its actions within the chosen tool set. Turning it off stops what they started, at once."),
    m("mcp.profile", "agents", "Tool server", "Tools offered to agents", "Offer agents a short curated set of Seyal's actions, or every action.").o(&[("curated", "Short list"), ("full", "Everything")]),
    m("integrations.auto_register", "agents", "Tool server", "Register with agent tools", "On start, register Seyal's tool server with the agent command-line tools you have installed."),
    m("integrations.auto_register_status", "agents", "Tool server", "Last tool registration", "What the latest automatic registration with the agent command-line tools reported. A record, not a preference.").c(Control::ReadOnly),
    // agents: Agent state and hooks
    m("agent.report_ttl_secs", "agents", "Agent state and hooks", "How long an agent's own report counts", "How long what an agent reports about itself outranks what Seyal sees. Typical: 120 seconds.").u("s"),
    m("agent.wait_max_secs", "agents", "Agent state and hooks", "Longest an approval keeps an agent waiting", "If an agent asks for approval or asks a question and nothing reports an answer, Seyal stops showing it as waiting after this long. Typical: 15 minutes.").u("s"),
    m("agent.hook_post_tool", "agents", "Agent state and hooks", "Clear answered approvals sooner", "Adds a small step after every tool call an agent makes, so an approval you answered clears at once. Each tool call starts one extra process. After changing it, run seyal --ctl hook install claude --yes (or codex --yes) again."),
    m("agents.detect_interval_ms", "agents", "Agent state and hooks", "How often to look for agents", "How often Seyal checks for newly started agents. 0 turns automatic detection off. Typical: 1000 ms.").u("ms"),
    m("activity.max_items", "agents", "Agent state and hooks", "Most background items listed", "The most agents and background programs listed at once. Typical: 100."),
    m("activity.min_age_secs", "agents", "Agent state and hooks", "Seconds before a program counts as running", "How long a program in a terminal runs before it is listed under Agents & processes, so instant commands do not flicker. Typical: 2."),
    m("activity.show_args", "agents", "Agent state and hooks", "Show full commands in background activity", "Show a background program's whole command line, with passwords masked, instead of only its name."),
    // agents: Agent browser
    m("browser.executable", "agents", "Agent browser", "Agent browser program", "The Chromium-based browser agents drive: a program name or a full path. Empty finds one for you.").c(Control::Select).src("browsers"),
    m("browser.headed", "agents", "Agent browser", "Show the agent browser window", "Open agent browsers as visible windows. Off runs them without a window."),
    m("browser.max_instances", "agents", "Agent browser", "Most agent browsers at once", "How many agent browsers may be open together. Typical: 4."),
    // notifications: Toasts
    m("ui.toasts", "notifications", "Toasts", "Pop-up notices", "Which pop-ups appear. Important shows errors, agents that need you or fail, and brief feedback for what you just did. All also shows agents that finish. Off shows none, and every item stays in the notification centre.").o(&[("all", "All"), ("important", "Important only"), ("off", "Off")]),
    m("notify.position", "notifications", "Toasts", "In-app alert corner", "Corner where in-app alerts appear.").o(&[("top_right", "Top right"), ("top_left", "Top left"), ("bottom_right", "Bottom right"), ("bottom_left", "Bottom left")]).c(Control::Tiles),
    // notifications: Alert routing
    m("notify.channel", "notifications", "Alert routing", "Where alerts appear", "For agents that finished or need you.").o(CHANNEL).c(Control::Select),
    m("notify.delay_ms", "notifications", "Alert routing", "Alert delay", "Wait before showing an alert. It is dropped if you saw the pane meanwhile.").u("ms"),
    m("notify.subagents", "notifications", "Alert routing", "Sub-agent alerts", "Whether sub-agents raise their own alerts.").o(&[("suppress", "Hide"), ("show", "Show")]),
    // notifications: Sounds
    m("notify.sound_done", "notifications", "Sounds", "Sound when an agent finishes", "Sound name. Empty is silent.").c(Control::Select).src("sounds"),
    m("notify.sound_request", "notifications", "Sounds", "Sound when an agent needs you", "Sound name. Empty is silent.").c(Control::Select).src("sounds"),
    // notifications: Terminal bell
    m("term.bell", "notifications", "Terminal bell", "Terminal bell", "How a bell from a program is announced.").c(Control::Select),
    m("term.bell_min_interval_ms", "notifications", "Terminal bell", "Shortest time between bells", "A session announces its bell at most this often. Typical: 1000 ms.").u("ms"),
    // privacy: Timeline
    m("timeline.states", "privacy", "Timeline", "Record state changes", "Remember each pane's working, needs you, failed, done and idle changes. No screen content.").x("Seyal remembers each pane's state changes in memory, up to the age you choose, so you and agents can see what happened. It records no screen content, writes nothing to disk, and a restart empties it."),
    m("timeline.snapshots", "privacy", "Timeline", "Screen history", "Keep masked pictures of pane screens in memory so you and agents can look back. They are never written to disk and are gone after a restart.").x("Seyal keeps masked pictures of pane screens in memory, up to the age you choose. Any agent or tool allowed to read a pane can read them, including a secret that was on screen and has since been cleared. Nothing is written to disk, and a restart empties them."),
    m("timeline.scope", "privacy", "Timeline", "Panes to record", "Record panes that have an agent, or every pane.").o(&[("agents", "Agent panes"), ("all", "Every pane")]),
    m("timeline.max_age_mins", "privacy", "Timeline", "Keep history for", "Older state changes and screens are deleted automatically.").o(HISTORY_AGE).u("minutes").c(Control::Select),
    // privacy: Remote input
    m("clipboard.remote_write", "privacy", "Remote input", "Let remote programs set the clipboard", "Allow clipboard writes that come from a remote host."),
    // advanced: Timeline limits
    m("timeline.snapshot_interval_secs", "advanced", "Timeline limits", "Shortest time between saved screens", "While a pane's screen keeps changing, Seyal saves it at most this often. Typical: 10 seconds.").u("s"),
    m("timeline.pane_bytes", "advanced", "Timeline limits", "History memory per pane", "The most memory one pane's saved history may use. At the limit, that pane's oldest saved screens are dropped first. Typical: 4 MB.").c(Control::Select).o(BYTES_PANE),
    m("timeline.total_bytes", "advanced", "Timeline limits", "History memory, all panes", "The most memory saved history may use across every pane together. At the limit, the oldest saved screens go first, then older state changes; each pane keeps its latest. Typical: 32 MB.").c(Control::Select).o(BYTES_TOTAL),
    // advanced: Remote and jobs
    m("remote.stale_secs", "advanced", "Remote and jobs", "Mark a remote host stale after", "A remote host not heard from for this long is shown as stale. Typical: 60 seconds.").u("s"),
    m("jobs.retention_secs", "advanced", "Remote and jobs", "Keep finished jobs for", "How long a finished job and its log are kept. A job can set its own time. Typical: 1 hour.").u("s"),
    // advanced: Configuration file only
    m("update.release_source", "advanced", "Configuration file only", "Update address", "The https address Seyal checks for newer releases. Empty uses the project's GitHub releases.").f(),
    m("ui.process_icons", "advanced", "Configuration file only", "Program icons", "Add or change which glyph and colour stand for a program: a glyph, a #RRGGBB colour and program names, entries separated by semicolons.").f(),
    m("workspace.name_adjectives", "advanced", "Configuration file only", "Workspace name adjectives", "Words for generated workspace names such as quiet-harbor. Separate them with commas.").f(),
    m("workspace.name_nouns", "advanced", "Configuration file only", "Workspace name nouns", "Words for generated workspace names such as quiet-harbor. Separate them with commas.").f(),
    m("ui.sidebar_row", "advanced", "Configuration file only", "Sidebar row text", "What each sidebar row says. Use {name}, {state}, {tabs}, {kind} and {host} where you want those details.").f(),
    m("term.title_template", "advanced", "Configuration file only", "Pane title text", "What a pane's title says. Use {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab} and {host} where you want those details.").f(),
    m("mux.column_presets", "advanced", "Configuration file only", "Column widths to cycle through", "The widths, from 0.2 to 1.0 of the tab, that the cycle-columns command steps through. Separate them with commas.").f(),
    m("term.font_fallback", "advanced", "Configuration file only", "Extra font", "One more font to try for characters the terminal font lacks.").f(),
    m("agents.wrappers", "advanced", "Configuration file only", "Extra programs that start agents", "Programs, such as a launcher script, that start an agent for you, so Seyal still recognises it. Added to the built-in list. Separate them with commas.").f(),
    m("activity.ignore", "advanced", "Configuration file only", "Programs to leave out of background activity", "Programs the inbox's Working group skips, such as helpers an agent starts. Separate them with commas.").f(),
    m("mcp.tools_allow", "advanced", "Configuration file only", "Extra tools to offer", "Actions to add to the short list, separated by commas.").f(),
    m("mcp.tools_deny", "advanced", "Configuration file only", "Tools to hide", "Tools to hide from agents, separated by commas.").f(),
    m("browser.extra_args", "advanced", "Configuration file only", "Extra browser options", "Extra options for the agent browser, separated by spaces. For example, a proxy or a window size.").f(),
    m("browser.allowed_schemes", "advanced", "Configuration file only", "Addresses the agent browser may open", "The kinds of address it may load, such as http and https. Add file to allow local files. Separate them with commas.").f(),
    m("term.theme_mode", "advanced", "Configuration file only", "Theme follows", "Use one terminal theme always, or switch between the light and dark themes below as the appearance changes.").o(&[("fixed", "One theme"), ("auto", "Light or dark")]).f(),
    m("term.theme_light", "advanced", "Configuration file only", "Light theme", "The theme used when the appearance is light and the theme follows it. A built-in or saved theme name.").f(),
    m("term.theme_dark", "advanced", "Configuration file only", "Dark theme", "The theme used when the appearance is dark and the theme follows it. A built-in or saved theme name.").f(),
];

fn meta(key: &str) -> Option<&'static Meta> {
    META.iter().find(|x| x.key == key)
}

/// Sentence-case label made from a key's last segment, for settings with no entry.
fn derived_label(key: &str) -> String {
    let tail = key.rsplit('.').next().unwrap_or(key).replace('_', " ");
    let mut c = tail.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn value_label(value: &str) -> String {
    derived_label(value)
}

fn control_for(d: &Def, m: Option<&Meta>) -> Control {
    if let Some(c) = m.and_then(|m| m.control) {
        return c;
    }
    match d.kind {
        Kind::Bool => Control::Toggle,
        Kind::Choice(c) if c.len() <= 4 => Control::Segmented,
        Kind::Choice(_) => Control::Select,
        Kind::Int(..) => Control::Slider,
        Kind::Color | Kind::ColorPalette => Control::Swatch,
        Kind::Text => Control::Text,
    }
}

/// Choices of a list that depends on this machine, as `(value, label)`. The first entry is the
/// empty value (the default behaviour); the setting's own default is kept in the list so a
/// person can always go back to it.
fn discovered(d: &Def, source: &str) -> Vec<(String, String)> {
    let found = discovered_found(source);
    let none = match source {
        "shells" => "Login shell",
        "sounds" => "None",
        "browsers" => "Automatic",
        _ => return Vec::new(),
    };
    let mut list = vec![(String::new(), none.to_owned())];
    let default = (d.default)().as_str().unwrap_or("").to_owned();
    if !default.is_empty() && !found.iter().any(|(v, _)| *v == default) {
        list.push((default.clone(), format!("{} (default)", derived_label(&default))));
    }
    list.extend(found);
    list
}

/// What this machine has for a source, read at most once every few seconds however many rows
/// or replies ask (a settings listing asks once per sourced row).
fn discovered_found(source: &str) -> Vec<(String, String)> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type Cache = Vec<(String, Instant, Vec<(String, String)>)>;
    static CACHE: Mutex<Cache> = Mutex::new(Vec::new());
    const FRESH: Duration = Duration::from_secs(10);
    if let Ok(cache) = CACHE.lock()
        && let Some((_, at, found)) = cache.iter().find(|(s, ..)| s == source)
        && at.elapsed() < FRESH
    {
        return found.clone();
    }
    let found = scan_source(source);
    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|(s, ..)| s != source);
        cache.push((source.to_owned(), Instant::now(), found.clone()));
    }
    found
}

fn scan_source(source: &str) -> Vec<(String, String)> {
    match source {
        "shells" => shell_choices(&std::fs::read_to_string("/etc/shells").unwrap_or_default()),
        "sounds" => sound_choices(&sound_dirs()),
        "browsers" => seyal_browser::discover::installed_here()
            .into_iter()
            .map(|p| (p.display().to_string(), program_label(&p)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The login shells `/etc/shells` lists: absolute paths, one per line, `#` for comments.
fn shell_choices(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('/') && !out.iter().any(|(v, _)| v == line) {
            let label = line.rsplit('/').next().unwrap_or(line).to_owned();
            out.push((line.to_owned(), label));
        }
    }
    out
}

/// A program's name as a person knows it: the application bundle's name, else the file name.
fn program_label(path: &std::path::Path) -> String {
    let bundle = path
        .ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"))
        .and_then(|a| a.file_stem())
        .and_then(|s| s.to_str());
    bundle
        .or_else(|| path.file_name().and_then(|s| s.to_str()))
        .unwrap_or("Browser")
        .to_owned()
}

/// Where the system and the person keep notification sounds (a documented default per platform).
fn sound_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = vec![
        std::path::PathBuf::from("/System/Library/Sounds"),
        std::path::PathBuf::from("/usr/share/sounds/freedesktop/stereo"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.insert(1, std::path::Path::new(&home).join("Library/Sounds"));
    }
    dirs
}

/// Sound files in `dirs`, by name without extension, each once, in name order.
fn sound_choices(dirs: &[std::path::PathBuf]) -> Vec<(String, String)> {
    let mut names: Vec<String> = Vec::new();
    for dir in dirs {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let sound = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(e.to_ascii_lowercase().as_str(), "aiff" | "aif" | "wav" | "caf" | "ogg" | "oga" | "mp3")
            });
            if let (true, Some(stem)) = (sound, path.file_stem().and_then(|s| s.to_str()))
                && !names.iter().any(|n| n == stem)
            {
                names.push(stem.to_owned());
            }
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    names.into_iter().map(|n| (n.clone(), derived_label(&n))).collect()
}

fn options_for(d: &Def, m: Option<&Meta>) -> Vec<Value> {
    if let Some(m) = m.filter(|m| !m.source.is_empty()) {
        return discovered(d, m.source)
            .into_iter()
            .map(|(v, l)| json!({"value": v, "label": l}))
            .collect();
    }
    let given = m.map(|m| m.options).unwrap_or(&[]);
    if !given.is_empty() {
        return given
            .iter()
            .map(|(v, l)| match d.kind {
                Kind::Int(..) => json!({"value": v.parse::<i64>().unwrap_or_default(), "label": l}),
                _ => json!({"value": v, "label": l}),
            })
            .collect();
    }
    match d.kind {
        Kind::Choice(c) => c
            .iter()
            .map(|v| json!({"value": v, "label": value_label(v)}))
            .collect(),
        _ => Vec::new(),
    }
}

/// The additive `presentation` object of a settings row.
pub(crate) fn presentation(d: &Def) -> Value {
    let m = meta(d.key);
    let section = m.map_or("advanced", |m| m.section);
    let order = META.iter().position(|x| x.key == d.key);
    let (_, section_label, section_summary, section_cluster) = SECTIONS
        .iter()
        .find(|(id, ..)| *id == section)
        .copied()
        .unwrap_or(SECTIONS[SECTIONS.len() - 1]);
    let section_order = SECTIONS
        .iter()
        .position(|(id, ..)| *id == section)
        .unwrap_or(SECTIONS.len() - 1);
    let file_only = m.is_some_and(|m| m.file_only);
    let card = match m {
        Some(m) if !m.card.is_empty() => m.card,
        _ if file_only => CONFIG_CARD,
        _ => "More",
    };
    let group = m
        .map(|m| m.group)
        .filter(|g| !g.is_empty())
        .and_then(|g| GROUPS.iter().find(|(id, ..)| *id == g));
    json!({
        "section": section,
        "section_label": section_label,
        "section_summary": section_summary,
        "section_cluster": section_cluster,
        "section_order": section_order,
        "card": card,
        "order": order.unwrap_or(META.len()),
        "label": m.map_or_else(|| derived_label(d.key), |m| m.label.to_string()),
        "help": m.map_or(d.description, |m| m.help),
        "control": control_for(d, m).name(),
        "options": options_for(d, m),
        "unit": m.map_or("", |m| m.unit),
        "choices_from": m.map_or("", |m| m.source),
        "file_only": file_only,
        "group": group.map(|(id, label, help)| json!({"id": id, "label": label, "help": help})),
        "readonly": control_for(d, m) == Control::ReadOnly,
        "consent": crate::settings::is_consent_key(d.key),
        "consequence": m.map_or("", |m| m.consequence),
        "applies_when": m.and_then(|m| m.applies_when).map(|(key, values)| json!({"key": key, "values": values})),
    })
}

/// Free text a search should match besides the key: label and help.
pub(crate) fn search_text(d: &Def) -> (String, &'static str) {
    let m = meta(d.key);
    (
        m.map_or_else(|| derived_label(d.key), |m| m.label.to_string()),
        m.map_or(d.description, |m| m.help),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DEFS;

    /// The config-file-only list the owner approved, plus the legacy single fallback font that
    /// `term.font_fallbacks` replaces in the window.
    const CONFIG_ONLY: [&str; 17] = [
        "update.release_source",
        "ui.process_icons",
        "workspace.name_adjectives",
        "workspace.name_nouns",
        "ui.sidebar_row",
        "term.title_template",
        "mux.column_presets",
        "term.font_fallback",
        "agents.wrappers",
        "activity.ignore",
        "mcp.tools_allow",
        "mcp.tools_deny",
        "browser.extra_args",
        "browser.allowed_schemes",
        "term.theme_mode",
        "term.theme_light",
        "term.theme_dark",
    ];

    #[test]
    fn every_setting_has_a_label_and_plain_help() {
        for d in DEFS {
            let p = presentation(d);
            let help = p["help"].as_str().unwrap();
            assert!(
                help.len() >= 12,
                "{} needs help text: add a description to DEFS or an entry to META",
                d.key
            );
            assert!(!p["label"].as_str().unwrap().is_empty(), "{}", d.key);
        }
    }

    #[test]
    fn entries_match_the_registry() {
        let mut seen = std::collections::BTreeSet::new();
        for e in META {
            assert!(seen.insert(e.key), "{} is listed twice", e.key);
            let d = DEFS
                .iter()
                .find(|d| d.key == e.key)
                .unwrap_or_else(|| panic!("META lists unknown setting {}", e.key));
            assert!(
                SECTIONS.iter().any(|(id, ..)| *id == e.section),
                "{} uses unknown section {}",
                e.key,
                e.section
            );
            assert!(e.help.len() >= 12, "{} needs help text", e.key);
            assert!(!e.label.is_empty(), "{}", e.key);
            let control = control_for(d, Some(e));
            let fits = match d.kind {
                Kind::Bool => control == Control::Toggle,
                Kind::Choice(_) => matches!(
                    control,
                    Control::Segmented | Control::Select | Control::Tiles
                ),
                Kind::Int(..) => matches!(control, Control::Slider | Control::Select),
                Kind::Color => matches!(control, Control::Swatch | Control::ColorWell),
                Kind::ColorPalette => control == Control::Swatch,
                Kind::Text => matches!(
                    control,
                    Control::Text
                        | Control::Font
                        | Control::Chips
                        | Control::Record
                        | Control::File
                        | Control::Select
                        | Control::ReadOnly
                ),
            };
            assert!(fits, "{}: control {control:?} does not fit its type", e.key);
            if !e.group.is_empty() {
                assert!(GROUPS.iter().any(|(id, ..)| *id == e.group), "{}", e.key);
            }
            if !e.source.is_empty() {
                assert!(SOURCES.contains(&e.source), "{}", e.key);
                assert!(
                    control == Control::Select && matches!(d.kind, Kind::Text),
                    "{}: a discovered list is a select over text",
                    e.key
                );
            }
            // Option values are exactly the choices the registry accepts.
            match d.kind {
                Kind::Choice(c) if !e.options.is_empty() => {
                    let given: Vec<&str> = e.options.iter().map(|o| o.0).collect();
                    // `ui.sidebar_mode` still accepts its older name `workspaces` but does not offer it.
                    let accepted: Vec<&str> = c
                        .iter()
                        .copied()
                        .filter(|v| !(e.key == "ui.sidebar_mode" && *v == "workspaces"))
                        .collect();
                    assert_eq!(given, accepted, "{} option values", e.key);
                }
                Kind::Int(lo, hi) => {
                    for (v, _) in e.options {
                        let n: i64 = v.parse().unwrap();
                        assert!((lo..=hi).contains(&n), "{} option {v}", e.key);
                    }
                }
                _ if !e.options.is_empty() => panic!("{} cannot have options", e.key),
                _ => {}
            }
        }
    }

    #[test]
    fn a_consent_switch_says_what_turning_it_on_means() {
        for d in DEFS {
            if matches!(d.kind, Kind::Bool) && crate::settings::is_consent_key(d.key) {
                let p = presentation(d);
                assert!(
                    p["consequence"].as_str().is_some_and(|c| c.len() >= 40),
                    "{} is a consent switch: give it a consequence in META",
                    d.key
                );
            }
        }
    }

    #[test]
    fn unmapped_settings_fall_into_advanced() {
        let d = Def {
            key: "example.new_setting",
            kind: Kind::Int(1, 9),
            default: || json!(3),
            description: "A setting added without presentation metadata",
        };
        let p = presentation(&d);
        assert_eq!(p["section"], "advanced");
        assert_eq!(p["label"], "New setting");
        assert_eq!(p["help"], d.description);
        assert_eq!(p["file_only"], false);
    }

    /// Coverage: every registry setting is mapped to exactly one section and card, or is listed
    /// as config-file-only (and then sits in the Advanced card for those). None is unreachable:
    /// each section exists, each card is named, and every section has a setting to show.
    #[test]
    fn every_setting_is_on_exactly_one_page_or_config_file_only() {
        let mut per_section = std::collections::BTreeMap::<&str, usize>::new();
        let mut config_only = Vec::new();
        for d in DEFS {
            let entries: Vec<&Meta> = META.iter().filter(|e| e.key == d.key).collect();
            assert_eq!(
                entries.len(),
                1,
                "{} must have exactly one entry in META (section and card)",
                d.key
            );
            let e = entries[0];
            assert!(!e.card.is_empty(), "{} has no card", d.key);
            assert!(
                SECTIONS.iter().any(|(id, ..)| *id == e.section),
                "{} is on no page",
                d.key
            );
            let p = presentation(d);
            assert_eq!(p["section"], e.section, "{}", d.key);
            assert_eq!(p["card"], e.card, "{}", d.key);
            if e.file_only {
                config_only.push(d.key);
                assert_eq!(e.section, "advanced", "{}", d.key);
                assert_eq!(e.card, CONFIG_CARD, "{}", d.key);
                // Config-file-only must never hide a setting that needs a person's say.
                assert!(
                    !crate::settings::is_consent_key(d.key) || d.key == "update.release_source",
                    "{} needs a person's say, so it must stay in the window",
                    d.key
                );
            } else {
                assert_ne!(e.card, CONFIG_CARD, "{} would be unreachable", d.key);
            }
            *per_section.entry(e.section).or_default() += 1;
        }
        config_only.sort_unstable();
        let mut expect = CONFIG_ONLY.to_vec();
        expect.sort_unstable();
        assert_eq!(config_only, expect, "the config-file-only list");
        for (id, label, ..) in SECTIONS {
            // Shortcuts, Agents and the others also carry data the window gets from actions.
            assert!(per_section.contains_key(*id), "the {label} page has no setting");
        }
        assert_eq!(META.len(), DEFS.len(), "META and DEFS list the same settings");
    }

    #[test]
    fn sections_are_clustered_in_order() {
        let clusters: Vec<u8> = SECTIONS.iter().map(|s| s.3).collect();
        assert!(clusters.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(SECTIONS.len(), 10);
        assert_eq!(SECTIONS[9].0, "advanced");
    }

    /// Memory and size limits are presets in the window, not hidden in the file.
    #[test]
    fn size_limits_are_dropdowns_of_presets() {
        for key in [
            "term.scrollback_bytes",
            "timeline.pane_bytes",
            "timeline.total_bytes",
        ] {
            let d = DEFS.iter().find(|d| d.key == key).unwrap();
            let p = presentation(d);
            assert_eq!(p["file_only"], false, "{key}");
            assert_eq!(p["control"], "select", "{key}");
            assert!(p["options"].as_array().unwrap().len() >= 3, "{key}");
        }
    }

    /// Jargon a customer should not meet on the Advanced page.
    #[test]
    fn advanced_wording_has_no_unexplained_jargon() {
        for e in META.iter().filter(|e| e.section == "advanced") {
            for word in [
                "supervisor",
                "manifest",
                "spawn",
                "heap",
                "TTL",
                "hook_post",
            ] {
                assert!(
                    !e.label.contains(word) && !e.help.contains(word),
                    "{}: say it without {word}",
                    e.key
                );
            }
        }
    }

    #[test]
    fn discovered_lists_come_from_the_machine_and_keep_the_default() {
        let shells = shell_choices("# comment\n/bin/zsh\n  /bin/bash \n/bin/zsh\nnologin\n");
        assert_eq!(
            shells,
            [("/bin/zsh".into(), "zsh".into()), ("/bin/bash".into(), "bash".into())]
        );
        let dir = std::env::temp_dir().join(format!("seyal-sounds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["Pop.aiff", "glass.wav", "notes.txt"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let sounds = sound_choices(std::slice::from_ref(&dir));
        let _ = crate::test_support::remove_own(&dir);
        assert_eq!(
            sounds,
            [("glass".into(), "Glass".into()), ("Pop".into(), "Pop".into())]
        );
        assert_eq!(
            program_label(std::path::Path::new(
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
            )),
            "Google Chrome"
        );
        assert_eq!(program_label(std::path::Path::new("/usr/bin/chromium")), "chromium");
        // The list starts with the empty value and holds the setting's default.
        let d = DEFS.iter().find(|d| d.key == "notify.sound_done").unwrap();
        let list = discovered(d, "sounds");
        assert_eq!(list[0].0, "");
        assert!(list.iter().any(|(v, _)| v == "chime"));
    }

    #[test]
    fn choice_options_cover_every_choice() {
        for d in DEFS {
            if let Kind::Choice(c) = d.kind {
                let o = options_for(d, meta(d.key));
                // `ui.sidebar_mode` still accepts its older name `workspaces` but does not offer it.
                let legacy = usize::from(d.key == "ui.sidebar_mode");
                assert_eq!(o.len() + legacy, c.len(), "{}", d.key);
            }
        }
    }
}
