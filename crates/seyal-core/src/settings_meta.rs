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
    Select,
    Stepper,
    Swatch,
    Font,
    Text,
    /// A record the program writes (shown as text, never edited).
    ReadOnly,
}

impl Control {
    fn name(self) -> &'static str {
        match self {
            Control::Toggle => "toggle",
            Control::Segmented => "segmented",
            Control::Select => "select",
            Control::Stepper => "stepper",
            Control::Swatch => "swatch",
            Control::Font => "font",
            Control::Text => "text",
            Control::ReadOnly => "readonly",
        }
    }
}

/// Sections in window order: (id, label). `advanced` collects every unmapped setting.
pub(crate) const SECTIONS: &[(&str, &str)] = &[
    ("appearance", "Appearance"),
    ("terminal", "Terminal"),
    ("workspaces", "Workspaces & tabs"),
    ("agents", "Agents & attention"),
    ("notifications", "Notifications"),
    ("privacy", "Privacy & recording"),
    ("keyboard", "Keyboard"),
    ("advanced", "Advanced"),
];

/// Settings shown together as one row: (id, label, help).
pub(crate) const GROUPS: &[(&str, &str, &str)] = &[
    (
        "status_colours",
        "Status colours",
        "Each state also has a word and a shape, so colour is never the only signal.",
    ),
    (
        "terminal_font",
        "Terminal font",
        "The font and size used inside every pane. Needs a monospaced font.",
    ),
];

struct Meta {
    key: &'static str,
    section: &'static str,
    label: &'static str,
    help: &'static str,
    /// `None`: derived from the setting's type.
    control: Option<Control>,
    /// `(value, label)`; empty: every choice is labelled from its value.
    options: &'static [(&'static str, &'static str)],
    unit: &'static str,
    /// Set in the config file only: a resource limit a person rarely tunes. Clients leave it out
    /// of their settings window; the setting still exists in the registry, `settings.get/set`,
    /// the tool server, `config.example.toml` and the docs.
    file_only: bool,
    group: &'static str,
    /// What turning a consent setting on means, in plain words; a client shows it before asking.
    consequence: &'static str,
}

const fn m(
    key: &'static str,
    section: &'static str,
    label: &'static str,
    help: &'static str,
) -> Meta {
    Meta {
        key,
        section,
        label,
        help,
        control: None,
        options: &[],
        unit: "",
        file_only: false,
        group: "",
        consequence: "",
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
}

const APPEARANCE: &[(&str, &str)] = &[("system", "System"), ("light", "Light"), ("dark", "Dark")];
const LIGHT_PALETTE: &[(&str, &str)] = &[("light", "Default"), ("sand", "Sand")];
const DARK_PALETTE: &[(&str, &str)] = &[("graphite", "Graphite"), ("aurora", "Aurora")];
const SIGNALS: &[(&str, &str)] = &[("classic", "Classic"), ("quiet", "Quiet"), ("full", "Full")];
const HISTORY_AGE: &[(&str, &str)] = &[
    ("15", "15 minutes"),
    ("60", "1 hour"),
    ("360", "6 hours"),
    ("1440", "24 hours"),
];
const THEME: &[(&str, &str)] = &[
    ("auto", "Follow my terminal config or the system"),
    ("dark", "Dark"),
    ("light", "Light"),
    ("shell", "Terminal engine defaults"),
];
const CHANNEL: &[(&str, &str)] = &[
    ("in_app", "In the app"),
    ("system", "System notification"),
    ("outer", "Outer terminal"),
    ("off", "Off"),
];
const SIDEBAR_MODE: &[(&str, &str)] = &[
    ("workspaces", "Tabs only (older name)"),
    ("tabs", "Tabs only"),
    ("panes", "Tabs and panes"),
];
const TAB_PLACEMENT: &[(&str, &str)] = &[("sidebar", "Sidebar"), ("titlebar", "Title bar")];

/// Settings with presentation. Order within a section is table order.
const META: &[Meta] = &[
    // Appearance
    m("ui.appearance", "appearance", "Appearance", "Follow the system, or always use light or dark chrome. The terminal palette is chosen separately.").o(APPEARANCE),
    m("ui.font", "appearance", "Interface font", "The font for menus, labels and tabs: system (the platform interface face), or family names separated by commas, the first installed one used."),
    m("ui.light_palette", "appearance", "Light palette", "Colours for the sidebar, tabs and pane headers in light appearance.").o(LIGHT_PALETTE),
    m("ui.dark_palette", "appearance", "Dark palette", "Colours for the sidebar, tabs and pane headers in dark appearance.").o(DARK_PALETTE),
    m("ui.accent", "appearance", "Accent colour", "Highlight colour for selection and focus. Empty uses the palette's own accent."),
    m("ui.workspace_colors", "appearance", "Workspace colours", "Used on tab stripes, focus outlines and the sidebar only. Status colours never use these."),
    m("ui.status_working", "appearance", "Working", "Colour for verified agent activity.").g("status_colours"),
    m("ui.status_waiting", "appearance", "Needs you", "Colour for an agent waiting for input or approval.").g("status_colours"),
    m("ui.status_running", "appearance", "Done", "Colour for a running command or a successful finish.").g("status_colours"),
    m("ui.status_failed", "appearance", "Failed", "Colour for a verified failure.").g("status_colours"),
    m("ui.status_idle", "appearance", "Idle", "Colour for a verified idle agent.").g("status_colours"),
    m("ui.text_size", "appearance", "Interface text size", "Size of sidebar, tabs and dialogs. Does not change terminal text.").u("pt"),
    m("term.font_family", "appearance", "Terminal font", "The font used inside every pane. Needs a monospaced font.").c(Control::Font).g("terminal_font"),
    m("term.font_size", "appearance", "Terminal font size", "Size of terminal text.").u("pt").g("terminal_font"),
    m("ui.pane_header", "appearance", "Pane header detail", "How much each pane header shows."),
    m("term.animations", "appearance", "Animations", "Animate panes and popovers."),
    m("term.reduced_motion", "appearance", "Reduce motion", "Turn animations off. Seyal also follows the system setting."),
    // Terminal
    m("term.theme", "terminal", "Terminal colours", "Which colours the terminal uses, independent of the window appearance.").o(THEME).c(Control::Select),
    m("term.font_style", "terminal", "Font style", "Normal or italic terminal text."),
    m("term.font_ligatures", "terminal", "Ligatures", "Join characters such as -> into one symbol when the font supports it."),
    m("term.line_height", "terminal", "Line height", "Row height as a percentage of the font's own.").u("%"),
    m("term.cursor_style", "terminal", "Cursor shape", "Shape of the text cursor."),
    m("term.cursor_blink", "terminal", "Blinking cursor", "Blink the text cursor."),
    m("term.copy_on_release", "terminal", "Copy on select", "Copy the selection to the clipboard as soon as you release the pointer."),
    m("term.paste_warning", "terminal", "Warn before risky paste", "Ask before pasting several lines or control characters.").o(&[("unsafe", "When risky"), ("never", "Never")]),
    m("terminal.click_to_move_cursor", "terminal", "Click to move the cursor", "A plain click on the shell's command line moves the text cursor there."),
    m("terminal.shell_integration", "terminal", "Shell integration", "Let zsh, bash and fish report prompts and command results. Needed for command status."),
    m("terminal.image_paste", "terminal", "Paste images", "How an image on the clipboard is pasted into a pane.").c(Control::Select),
    m("shell.program", "terminal", "Shell", "Program to start in new panes. Empty uses your login shell."),
    // Workspaces & tabs
    m("ui.sidebar", "workspaces", "Sidebar", "Show the tab sidebar in full, as a narrow rail, or hide it."),
    m("ui.tabs", "workspaces", "Tab placement", "Where the active workspace's tabs are listed. They are in the title bar whenever the sidebar is hidden or does not fit.").o(TAB_PLACEMENT),
    m("ui.sidebar_mode", "workspaces", "Sidebar depth", "Whether the sidebar lists the active tab's panes under it.").o(SIDEBAR_MODE),
    m("ui.sidebar_width", "workspaces", "Sidebar width", "Width of the expanded sidebar.").u("cells"),
    m("ui.sidebar_padding", "workspaces", "Sidebar padding", "Space at the sides of the sidebar rows.").u("pt"),
    m("ui.sidebar_spacing", "workspaces", "Sidebar row spacing", "Space between sidebar rows.").u("pt"),
    m("ui.right_panel", "workspaces", "Right panel", "Changed files and diff, or the folder, for the focused pane. Auto shows it while the pane has an agent or its repository has changes."),
    m("ui.show_pane_header", "workspaces", "Show pane headers", "Show each pane's header and its controls."),
    m("ui.show_pane_cwd", "workspaces", "Show folder in pane details", "Show the working directory in pane details."),
    m("ui.show_process", "workspaces", "Show running program", "Show the name of the program running in a pane."),
    m("ui.show_process_icon", "workspaces", "Show program icon", "Show a coloured tile with a glyph for the program on sidebar rows, the rail and pane headers."),
    m("ui.process_icons", "workspaces", "Program icons", "Add or change which glyph and colour stand for a program: a glyph, a #RRGGBB colour and program names, entries separated by semicolons. Set in the config file.").f(),
    m("ui.show_pane_status", "workspaces", "Show agent status", "Show verified agent status in pane headers."),
    m("ui.pane_padding", "workspaces", "Pane padding", "Space between a pane's side edges and its text. The bottom keeps 4 less.").u("pt"),
    m("ui.pane_gap", "workspaces", "Pane gap", "Space between split panes.").u("pt"),
    m("ui.border_width", "workspaces", "Border width", "Thickness of pane and sidebar borders.").u("pt"),
    m("ui.corner_radius", "workspaces", "Control corner radius", "Roundness of selections and controls.").u("pt"),
    m("ui.pane_radius", "workspaces", "Pane corner radius", "Roundness of pane corners.").u("pt"),
    m("ui.window_inset", "workspaces", "Window margin", "Margin around the panes so rounded window corners do not clip them. 0 turns it off.").u("pt"),
    m("workspace.name_adjectives", "workspaces", "Workspace name adjectives", "Words for generated workspace names such as quiet-harbor. Separate them with commas. Set in the config file.").f(),
    m("workspace.name_nouns", "workspaces", "Workspace name nouns", "Words for generated workspace names such as quiet-harbor. Separate them with commas. Set in the config file.").f(),
    m("mux.last_tab_behavior", "workspaces", "When the last tab closes", "Keep an empty workspace, or end its session.").o(&[("keep_empty", "Keep it empty"), ("close_session", "Close the session")]),
    m("mux.undo_close_secs", "workspaces", "Undo close for", "How long a closed pane's session is kept so you can reopen it.").u("s"),
    m("mux.zoom_focus", "workspaces", "Focus while zoomed", "What focusing another pane does while one is zoomed.").c(Control::Select),
    m("mux.cwd_inherit", "workspaces", "New pane folder", "Where a new split or tab starts: your shell's default, or the folder of the pane it came from.").o(&[("none", "Shell default"), ("source", "Same as the source pane")]),
    m("layout.autobalance", "workspaces", "Keep splits even", "Share space equally after a split, close or move."),
    m("confirm.pane", "workspaces", "Ask before closing a pane", "Ask before closing a pane that is running a program. An idle pane closes at once and can be reopened for a while."),
    m("confirm.tab", "workspaces", "Ask before closing a tab", "Ask before closing an idle tab."),
    m("confirm.workspace", "workspaces", "Ask before closing a workspace", "Ask before closing an idle workspace."),
    m("quit.behavior", "workspaces", "When you close or quit Seyal", "What closing the window or quitting does while programs or agents are running. Ask lists them first. Stop everything still asks while an agent is working or needs you.").o(&[("ask", "Ask"), ("keep", "Keep running"), ("stop", "Stop everything")]),
    m("ui.swipe", "workspaces", "Trackpad swipe", "What a horizontal swipe does.").o(&[("off", "Nothing"), ("sidebar", "Toggle sidebar"), ("tabs", "Switch tabs")]),
    m("ui.pinch_zoom", "workspaces", "Pinch to zoom text", "Pinch gestures change the terminal font size."),
    m("term.focus_follows_pointer", "workspaces", "Focus follows pointer", "Focus the pane under the pointer when it moves."),
    // Agents & attention
    m("ui.status_item", "agents", "Show Seyal in the menu bar", "On macOS, an icon in the menu bar lists the agents and notices and brings the window back. It shows a count when something needs you."),
    m("ui.pane_signals", "agents", "Pane signals", "How a pane shows that an agent needs you or failed. Classic: header status only. Quiet: also marks the pane. Full: adds a ring and motion while the window is focused.").o(SIGNALS),
    m("agents.autodetect", "agents", "Detect agents automatically", "Notice agents you start in a pane by the program's name."),
    m("agents.auto_tab_cap", "agents", "Panes per tab for new agents", "New agents split the pane until the tab holds this many, then open a tab. 0 never opens one for that reason."),
    m("agents.auto_scheme", "agents", "Where new agents split", "Split the longer side of the focused pane, or follow the tab's own scheme.").o(&[("longest_side", "Longer side"), ("tab", "Tab scheme")]),
    m("agents.spawn_max_children", "agents", "Panes an agent may start", "Most panes a tool inside a pane may start below it. More needs your approval."),
    m("agents.spawn_max_depth", "agents", "Agent nesting depth", "Deepest spawn tree a tool may create. Deeper needs your approval."),
    m("agent.human_grace_secs", "agents", "Wait after you type", "Automation waits this long after you last typed.").u("s"),
    m("integrations.auto_register", "agents", "Register with agent tools", "On start, register Seyal's tool server with the agent command-line tools you have installed."),
    // Notifications
    m("notify.channel", "notifications", "Where alerts appear", "For agents that finished or need you.").o(CHANNEL).c(Control::Select),
    m("notify.position", "notifications", "In-app alert corner", "Corner where in-app alerts appear.").o(&[("top_right", "Top right"), ("top_left", "Top left"), ("bottom_right", "Bottom right"), ("bottom_left", "Bottom left")]).c(Control::Select),
    m("notify.delay_ms", "notifications", "Alert delay", "Wait before showing an alert. It is dropped if you saw the pane meanwhile.").u("ms"),
    m("notify.sound_done", "notifications", "Sound when an agent finishes", "Sound name. Empty is silent."),
    m("notify.sound_request", "notifications", "Sound when an agent needs you", "Sound name. Empty is silent."),
    m("notify.subagents", "notifications", "Sub-agent alerts", "Whether sub-agents raise their own alerts.").o(&[("suppress", "Hide"), ("show", "Show")]),
    m("ui.toasts", "notifications", "Pop-up notices", "Which pop-ups appear. Important only shows errors and questions that need you. All adds short confirmations. Off shows none, and everything stays in the notification centre.").o(&[("all", "All"), ("important", "Important only"), ("off", "Off")]),
    m("term.bell", "notifications", "Terminal bell", "How a bell from a program is announced.").c(Control::Select),
    // Privacy & recording
    m("timeline.snapshots", "privacy", "Screen history", "Keep masked pictures of pane screens in memory so you and agents can look back. They are never written to disk and are gone after a restart.").x("Seyal keeps masked pictures of pane screens in memory, up to the age you choose. Any agent or tool allowed to read a pane can read them, including a secret that was on screen and has since been cleared. Nothing is written to disk, and a restart empties them."),
    m("timeline.states", "privacy", "Record state changes", "Remember each pane's working, needs you, failed, done and idle changes. No screen content.").x("Seyal remembers each pane's state changes in memory, up to the age you choose, so you and agents can see what happened. It records no screen content, writes nothing to disk, and a restart empties it."),
    m("timeline.scope", "privacy", "Panes to record", "Record panes that have an agent, or every pane.").o(&[("agents", "Agent panes"), ("all", "Every pane")]),
    m("timeline.max_age_mins", "privacy", "Keep history for", "Older state changes and screens are deleted automatically.").o(HISTORY_AGE).u("minutes").c(Control::Select),
    m("integrations.auto_register_status", "agents", "Last tool registration", "What the latest automatic registration with the agent command-line tools reported. A record, not a preference.").c(Control::ReadOnly),
    m("update.last_check_status", "privacy", "Last update check", "Date of the latest automatic update check. A record, not a preference.").c(Control::ReadOnly),
    m("update.auto_check", "privacy", "Check for updates", "Once a day, ask the release address whether a newer Seyal exists. It sends nothing else.").x("Once a day Seyal contacts the release address to ask whether a newer version exists. It sends nothing else. Turn it off to stop."),
    m("mcp.grant", "privacy", "Let agents use Seyal's tools", "Allow the tool server to offer agents Seyal's actions. Off, agents cannot drive Seyal.").x("Agent tools you connect to Seyal's tool server can then use its actions within the chosen tool set. Turning it off stops what they started, at once."),
    m("clipboard.remote_write", "privacy", "Let remote programs set the clipboard", "Allow clipboard writes that come from a remote host."),
    // Advanced: everything a person rarely changes, in plain words. Typical values are the defaults.
    m("term.scrollback_bytes", "advanced", "Scrollback memory per pane", "How much earlier output each pane keeps so you can scroll back. When it is full, the oldest lines are dropped. Typical: about 10 MB.").f(),
    m("timeline.pane_bytes", "advanced", "History memory per pane", "The most memory one pane's saved history may use. At the limit, that pane's oldest saved screens are dropped first. Typical: 4 MB.").f(),
    m("timeline.total_bytes", "advanced", "History memory, all panes", "The most memory saved history may use across every pane together. At the limit, the oldest saved screens go first, then older state changes; each pane keeps its latest. Typical: 32 MB.").f(),
    m("timeline.snapshot_interval_secs", "advanced", "Shortest time between saved screens", "While a pane's screen keeps changing, Seyal saves it at most this often. Typical: 10 seconds.").u("s").f(),
    m("mux.minimum_pane_cells", "advanced", "Smallest pane size", "A pane cannot be resized below this many columns and rows. Typical: 8.").u("cells").f(),
    m("mux.column_presets", "advanced", "Column widths to cycle through", "The widths, from 0.2 to 1.0 of the tab, that the cycle-columns command steps through. Separate them with commas."),
    m("mux.drop_preview_delay_ms", "advanced", "Drop preview delay", "How long a dragged pane rests over a spot before Seyal shows where it would land. Typical: 150 ms.").u("ms"),
    m("ui.sidebar_row", "advanced", "Sidebar row text", "What each sidebar row says. Use {name}, {state}, {tabs}, {kind} and {host} where you want those details."),
    m("term.title_template", "advanced", "Pane title text", "What a pane's title says. Use {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab} and {host} where you want those details."),
    m("term.font_fallback", "advanced", "Extra font", "One more font to try for characters the terminal font lacks."),
    m("term.font_fallbacks", "advanced", "Backup fonts", "Fonts to try, in order, when the terminal font is missing or lacks a character. Separate them with commas."),
    m("term.theme_file", "advanced", "Theme file", "Path to a colour theme file in a format Seyal can import."),
    m("term.theme_mode", "advanced", "Theme follows", "Use one terminal theme always, or switch between the light and dark themes below as the appearance changes.").o(&[("fixed", "One theme"), ("auto", "Light or dark")]),
    m("term.theme_light", "advanced", "Light theme", "The theme used when the appearance is light and the theme follows it. A built-in or saved theme name."),
    m("term.theme_dark", "advanced", "Dark theme", "The theme used when the appearance is dark and the theme follows it. A built-in or saved theme name."),
    m("term.bell_min_interval_ms", "advanced", "Shortest time between bells", "A session announces its bell at most this often. Typical: 1000 ms.").u("ms").f(),
    m("agents.wrappers", "advanced", "Extra programs that start agents", "Programs, such as a launcher script, that start an agent for you, so Seyal still recognises it. Added to the built-in list. Separate them with commas."),
    m("agents.detect_interval_ms", "advanced", "How often to look for agents", "How often Seyal checks for newly started agents. 0 turns automatic detection off. Typical: 1000 ms.").u("ms").f(),
    m("agent.report_ttl_secs", "advanced", "How long an agent's own report counts", "How long what an agent reports about itself outranks what Seyal sees. Typical: 120 seconds.").u("s").f(),
    m("agent.wait_max_secs", "advanced", "Longest an approval keeps an agent waiting", "If an agent asks for approval or asks a question and nothing reports an answer, Seyal stops showing it as waiting after this long. Typical: 15 minutes.").u("s").f(),
    m("agent.hook_post_tool", "advanced", "Clear answered approvals sooner", "Adds a small step after every tool call an agent makes, so an approval you answered clears at once. Each tool call starts one extra process. After changing it, run seyal --ctl hook install claude --yes (or codex --yes) again."),
    m("activity.ignore", "advanced", "Programs to leave out of background activity", "Programs the inbox's Working group skips, such as helpers an agent starts. Separate them with commas."),
    m("activity.max_items", "advanced", "Most background items listed", "The most agents and background programs listed at once. Typical: 100.").f(),
    m("activity.show_args", "advanced", "Show full commands in background activity", "Show a background program's whole command line, with passwords masked, instead of only its name."),
    m("browser.executable", "advanced", "Agent browser program", "The Chromium-based browser agents drive: a program name or a full path. Empty finds one for you."),
    m("browser.headed", "advanced", "Show the agent browser window", "Open agent browsers as visible windows. Off runs them without a window."),
    m("browser.allowed_schemes", "advanced", "Addresses the agent browser may open", "The kinds of address it may load, such as http and https. Add file to allow local files. Separate them with commas."),
    m("browser.max_instances", "advanced", "Most agent browsers at once", "How many agent browsers may be open together. Typical: 4.").f(),
    m("browser.extra_args", "advanced", "Extra browser options", "Extra options for the agent browser, separated by spaces. For example, a proxy or a window size."),
    m("mcp.profile", "advanced", "Tools offered to agents", "Offer agents a short curated set of Seyal's actions, or every action.").o(&[("curated", "Short list"), ("full", "Everything")]),
    m("mcp.tools_allow", "advanced", "Extra tools to offer", "Actions to add to the short list, separated by commas."),
    m("mcp.tools_deny", "advanced", "Tools to hide", "Tools to hide from agents, separated by commas."),
    m("update.release_source", "advanced", "Update address", "The https address Seyal checks for newer releases. Empty uses the project's GitHub releases."),
    m("core.restore", "advanced", "Restore layout on start", "When Seyal's background service starts, recreate the saved layout with fresh shells.").o(&[("on", "On"), ("off", "Off")]),
    m("remote.stale_secs", "advanced", "Mark a remote host stale after", "A remote host not heard from for this long is shown as stale. Typical: 60 seconds.").u("s").f(),
    m("jobs.retention_secs", "advanced", "Keep finished jobs for", "How long a finished job and its log are kept. A job can set its own time. Typical: 1 hour.").u("s").f(),
    // Keyboard
    m("keys.prefix", "keyboard", "Sequence prefix", "Chord that starts a key sequence. Separate several with commas."),
    m("keys.sequence_timeout_ms", "keyboard", "Sequence timeout", "How long a started sequence waits for its next key.").u("ms"),
    m("keys.repeat_ms", "keyboard", "Repeat window", "How long a repeatable binding stays armed after it ran. 0 never repeats.").u("ms"),
    m("palette.keep_advanced", "keyboard", "Keep advanced commands visible", "Keep advanced commands in the command palette when you open it again."),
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
        Kind::Int(..) => Control::Stepper,
        Kind::Color | Kind::ColorPalette => Control::Swatch,
        Kind::Text => Control::Text,
    }
}

fn options_for(d: &Def, m: Option<&Meta>) -> Vec<Value> {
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
    let (section_label, section_order) = SECTIONS
        .iter()
        .enumerate()
        .find(|(_, (id, _))| *id == section)
        .map_or(("Advanced", SECTIONS.len() - 1), |(i, (_, l))| (*l, i));
    let group = m
        .map(|m| m.group)
        .filter(|g| !g.is_empty())
        .and_then(|g| GROUPS.iter().find(|(id, ..)| *id == g));
    json!({
        "section": section,
        "section_label": section_label,
        "section_order": section_order,
        "order": order.unwrap_or(META.len()),
        "label": m.map_or_else(|| derived_label(d.key), |m| m.label.to_string()),
        "help": m.map_or(d.description, |m| m.help),
        "control": control_for(d, m).name(),
        "options": options_for(d, m),
        "unit": m.map_or("", |m| m.unit),
        "file_only": m.is_some_and(|m| m.file_only),
        "group": group.map(|(id, label, help)| json!({"id": id, "label": label, "help": help})),
        "readonly": control_for(d, m) == Control::ReadOnly,
        "consent": crate::settings::is_consent_key(d.key),
        "consequence": m.map_or("", |m| m.consequence),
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
                SECTIONS.iter().any(|(id, _)| *id == e.section),
                "{} uses unknown section {}",
                e.key,
                e.section
            );
            assert!(e.help.len() >= 12, "{} needs help text", e.key);
            assert!(!e.label.is_empty(), "{}", e.key);
            let control = control_for(d, Some(e));
            let fits = match d.kind {
                Kind::Bool => control == Control::Toggle,
                Kind::Choice(_) => matches!(control, Control::Segmented | Control::Select),
                Kind::Int(..) => matches!(control, Control::Stepper | Control::Select),
                Kind::Color | Kind::ColorPalette => control == Control::Swatch,
                Kind::Text => matches!(control, Control::Text | Control::Font | Control::ReadOnly),
            };
            assert!(fits, "{}: control {control:?} does not fit its type", e.key);
            if !e.group.is_empty() {
                assert!(GROUPS.iter().any(|(id, ..)| *id == e.group), "{}", e.key);
            }
            // Option values are exactly the choices the registry accepts.
            match d.kind {
                Kind::Choice(c) if !e.options.is_empty() => {
                    let given: Vec<&str> = e.options.iter().map(|o| o.0).collect();
                    assert_eq!(given, c.to_vec(), "{} option values", e.key);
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

    const HISTORY_CAPS: [&str; 3] = [
        "timeline.snapshot_interval_secs",
        "timeline.pane_bytes",
        "timeline.total_bytes",
    ];

    #[test]
    fn every_setting_is_on_a_page_or_marked_file_only() {
        let mut shown = std::collections::BTreeMap::<String, usize>::new();
        let mut file_only = 0;
        for d in DEFS {
            let p = presentation(d);
            if p["file_only"] == true {
                file_only += 1;
                // Hiding a setting from the window must never hide one that needs a person's
                // say, except these memory and timing caps of the in-memory history, which stay
                // consent settings (changing them still needs approval) and live in the file.
                assert!(
                    !crate::settings::is_consent_key(d.key) || HISTORY_CAPS.contains(&d.key),
                    "{} needs a person's say, so it cannot be hidden from the window",
                    d.key
                );
                continue;
            }
            let section = p["section"].as_str().unwrap().to_owned();
            assert!(
                SECTIONS.iter().any(|(id, _)| *id == section),
                "{} is on no page: give it a section or mark it file only",
                d.key
            );
            *shown.entry(section).or_default() += 1;
        }
        assert!(file_only > 0);
        for (id, label) in SECTIONS {
            assert!(shown.contains_key(*id), "the {label} page would be empty");
        }
    }

    /// Resource limits are set in the config file only.
    #[test]
    fn size_and_count_limits_are_file_only() {
        for key in [
            "term.scrollback_bytes",
            "timeline.pane_bytes",
            "timeline.total_bytes",
            "activity.max_items",
            "browser.max_instances",
        ] {
            let d = DEFS.iter().find(|d| d.key == key).unwrap();
            assert_eq!(presentation(d)["file_only"], true, "{key}");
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
    fn choice_options_cover_every_choice() {
        for d in DEFS {
            if let Kind::Choice(c) = d.kind {
                let o = options_for(d, meta(d.key));
                assert_eq!(o.len(), c.len(), "{}", d.key);
            }
        }
    }
}
