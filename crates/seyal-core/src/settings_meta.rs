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
    (
        "interface",
        "Interface",
        "The chrome around your terminal",
        1,
    ),
    ("themes", "Themes", "One theme colours the whole app", 1),
    ("terminal", "Terminal", "Text, cursor and paste", 1),
    (
        "workspaces",
        "Workspaces",
        "How splits and new panes behave",
        2,
    ),
    ("shortcuts", "Shortcuts", "Key bindings", 2),
    (
        "agents",
        "Agents",
        "Integrate with the agents you have installed",
        3,
    ),
    ("browser", "Browser", "The browser agents drive", 3),
    (
        "notifications",
        "Notifications",
        "Alerts, toasts and sounds",
        3,
    ),
    (
        "privacy",
        "Privacy",
        "Recording and what leaves this machine",
        4,
    ),
    (
        "advanced",
        "Advanced",
        "What only the configuration file sets",
        4,
    ),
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
    /// One control that edits several settings: each option writes its `sets` and is current while
    /// one of its `matches` holds (see `PLACEMENT`). Empty: an ordinary setting.
    placement: &'static [Place],
    /// Not listed in a settings window: edited through another row, meaningful only to other
    /// clients, or an expert tuning value kept for the configuration file ("one human-facing
    /// option, full control in config"). It stays settable, searchable by key, documented and in
    /// the schema.
    hidden: bool,
    /// Points one step of the value takes on screen (0: the value is not a length). A client
    /// that shows lengths in points shows `value * points_per_unit`; the stored value is unchanged.
    points_per_unit: f32,
}

/// One option of a multi-setting control.
struct Place {
    id: &'static str,
    label: &'static str,
    /// What choosing it writes, as `(key, value)`.
    sets: &'static [(&'static str, &'static str)],
    /// The states it stands for: any one list whose pairs all hold.
    matches: &'static [&'static [(&'static str, &'static str)]],
}

/// Where the active workspace's tabs are listed, over `ui.tabs` and `ui.sidebar`. A hidden sidebar
/// has no tab list, so the tabs are in the title bar.
const PLACEMENT: &[Place] = &[
    Place {
        id: "sidebar",
        label: "Sidebar",
        sets: &[("ui.tabs", "sidebar"), ("ui.sidebar", "expanded")],
        matches: &[&[("ui.tabs", "sidebar"), ("ui.sidebar", "expanded")]],
    },
    Place {
        id: "rail",
        label: "Rail",
        sets: &[("ui.tabs", "sidebar"), ("ui.sidebar", "collapsed")],
        matches: &[&[("ui.tabs", "sidebar"), ("ui.sidebar", "collapsed")]],
    },
    Place {
        id: "titlebar",
        label: "Title bar",
        sets: &[("ui.tabs", "titlebar")],
        matches: &[&[("ui.tabs", "titlebar")], &[("ui.sidebar", "hidden")]],
    },
];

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
        placement: &[],
        hidden: false,
        points_per_unit: 0.0,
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
    const fn place(mut self, p: &'static [Place]) -> Self {
        self.placement = p;
        self
    }
    const fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
    const fn pts(mut self, per_unit: f32) -> Self {
        self.points_per_unit = per_unit;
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

const APPEARANCE: &[(&str, &str)] = &[("system", "System"), ("light", "Light"), ("dark", "Dark")];
const LIGHT_PALETTE: &[(&str, &str)] = &[("light", "Porcelain"), ("sand", "Sand")];
const DARK_PALETTE: &[(&str, &str)] = &[("graphite", "Graphite"), ("aurora", "Aurora")];
const SIGNALS: &[(&str, &str)] = &[("classic", "Classic"), ("quiet", "Quiet"), ("full", "Full")];
const HISTORY_AGE: &[(&str, &str)] = &[
    ("15", "15 minutes"),
    ("60", "1 hour"),
    ("360", "6 hours"),
    ("1440", "24 hours"),
];
/// The deliberate choices; the older values (auto, dark, light) are still read, as `app`.
const THEME: &[(&str, &str)] = &[
    ("app", "Match the app theme"),
    ("terminal_config", "Follow the terminal config or system"),
    ("porcelain", "Always Porcelain"),
    ("sand", "Always Sand"),
    ("graphite", "Always Graphite"),
    ("aurora", "Always Aurora"),
    ("shell", "Terminal engine defaults"),
];
const CHANNEL: &[(&str, &str)] = &[
    ("in_app", "In the app"),
    ("system", "System notification"),
    ("off", "Off"),
];
/// `workspaces` is the older name of `tabs` and is not offered; a file that still says it keeps working.
const SIDEBAR_MODE: &[(&str, &str)] = &[
    ("tabs", "Tabs only"),
    ("panes", "Tabs and panes"),
    ("workspaces", "Workspaces & tabs"),
];
/// `collapsed` is the stored name of the rail; configuration files keep working.
const SIDEBAR_STATE: &[(&str, &str)] = &[
    ("hidden", "Hidden"),
    ("collapsed", "Rail"),
    ("expanded", "Full"),
];
/// Points one stored sidebar width step takes (the sidebar width is stored in cells of this size;
/// seyal-term's `SIDEBAR_CELL_WIDTH` is the same number, and a test there keeps them equal).
pub(crate) const SIDEBAR_POINTS_PER_CELL: f32 = 174.0 / 28.0;
/// What turning a pack back on means (shown before a person confirms it).
const PACK_ON_MEANS: &str = "Its actions work again, and whatever it kept while it was off (hosts, schedules, plugins, records) takes effect. Nothing is deleted when a pack is turned off.";

const TAB_PLACEMENT: &[(&str, &str)] = &[("sidebar", "Sidebar"), ("titlebar", "Title bar")];

/// Settings with presentation. Order within a section is table order.
const META: &[Meta] = &[
    // general: Startup
    m("core.restore", "general", "Startup", "Restore layout on start", "Recreate the saved layout, with fresh shells, when the service starts.").o(&[("on", "On"), ("off", "Off")]),
    m("core.restore_card", "general", "Startup", "Offer to resume programs", "After a restart, ask before starting any program that can be resumed."),
    m("shell.program", "general", "Startup", "Shell", "The program new panes start. Empty uses your login shell.").c(Control::Select).src("shells"),
    // general: Connections (CONN-004): the one human switch; labels live in the config file.
    m("connections.revoke_close_panes", "general", "Connections", "Close agent panes on revoke", "Also close the panes an agent opened when its access ends."),
    m("connections.protection", "general", "Connections", "Protect production targets", "Ask before a multi-line paste or broadcast into a protected pane, such as prod.").x("Labels come from the [environments.<name>] tables of the config file; only prod is protected unless you change it. Agents need a grant that includes protected targets. Typing is never interrupted. Off turns every protection off and keeps the labels."),
    m("connections.remember_typed", "general", "Connections", "Remember hosts I type", "Hosts you reach by typing ssh wait in Recent, marked not saved."),
    // general: Closing
    m("confirm.pane", "general", "Closing", "Ask before closing a pane", "Ask before closing a pane that runs a program. An idle pane closes at once."),
    m("confirm.tab", "general", "Closing", "Ask before closing a tab", "Ask before closing an idle tab."),
    m("confirm.workspace", "general", "Closing", "Ask before closing a workspace", "Ask before closing an idle workspace."),
    m("mux.last_tab_behavior", "general", "Closing", "When the last tab closes", "Keep an empty workspace, or end its session.").o(&[("keep_empty", "Keep it empty"), ("close_session", "Close the session")]),
    m("mux.close_on_exit", "general", "Closing", "When a pane's program exits", "Typing exit at a shell prompt closes the pane. The choice covers every program.").o(&[("always", "After any exit"), ("clean", "After a clean exit"), ("never", "Keep it open")]),
    m("mux.undo_close_secs", "general", "Closing", "Undo close for", "How long a closed pane's session is kept so you can reopen it.").u("s"),
    m("quit.behavior", "general", "Closing", "When you close or quit Seyal", "What closing the window does while programs run. Stop everything still asks if an agent is busy.").o(&[("ask", "Ask"), ("keep", "Keep running"), ("stop", "Stop everything")]),
    // general: Menu bar
    m("ui.status_item", "general", "Menu bar", "Show Seyal in the menu bar", "On macOS, a menu bar icon lists agents and notices and counts what needs you."),
    // general: Updates
    m("update.auto_check", "general", "Updates", "Check for updates", "Once a day, ask the release address if a newer Seyal exists. Nothing else is sent.").x("Once a day Seyal contacts the release address to ask whether a newer version exists. It sends nothing else. Turn it off to stop."),
    m("update.last_check_status", "general", "Updates", "Last update check", "Date of the latest automatic update check. A record, not a preference.").c(Control::ReadOnly),
    // general: Packs
    m("packs.review", "general", "Packs", "Review", "Turn the Review feature group on or off. Off keeps its data and refuses its actions.").o(&[("on", "On"), ("off", "Off")]).c(Control::Select).x(PACK_ON_MEANS),
    m("packs.remote", "general", "Packs", "Remote", "Turn the Remote feature group on or off. Off keeps its data and refuses its actions.").o(&[("on", "On"), ("off", "Off")]).c(Control::Select).x(PACK_ON_MEANS),
    m("packs.plugins", "general", "Packs", "Plugins", "Turn the Plugins feature group on or off. Off keeps its data and refuses its actions.").o(&[("on", "On"), ("off", "Off")]).c(Control::Select).x(PACK_ON_MEANS),
    m("packs.teamwork", "general", "Packs", "Teamwork", "Turn the Teamwork feature group on or off. Off keeps its data and refuses its actions.").o(&[("on", "On"), ("off", "Off")]).c(Control::Select).x(PACK_ON_MEANS),
    m("packs.automation", "general", "Packs", "Automation", "Turn the Automation feature group on or off. Off keeps its data and refuses its actions.").o(&[("on", "On"), ("off", "Off")]).c(Control::Select).x(PACK_ON_MEANS),
    m("packs.browser", "general", "Packs", "Browser", "Turn the Browser feature group on or off. Off keeps its data and refuses its actions.").o(&[("on", "On"), ("off", "Off")]).c(Control::Select).x(PACK_ON_MEANS),
    // interface: Sidebar
    m("ui.tabs", "interface", "Tabs", "Tab placement", "Sidebar list, rail, or tabs in the title bar.").o(TAB_PLACEMENT).c(Control::Segmented).place(PLACEMENT),
    m("ui.sidebar", "interface", "Tabs", "Sidebar", "Hidden, a rail, or full rows.").o(SIDEBAR_STATE).hidden(),
    m("ui.shortcut_hints", "interface", "Tabs", "Shortcut hints", "Hold the command key to show each shortcut on its tab, workspace or button."),
    m("ui.shortcut_hints_delay_ms", "interface", "Tabs", "Hint delay", "How long to hold the command key before the hints show.").u("ms").hidden(),
    m("ui.tab_hover_delay_ms", "interface", "Tabs", "Tab preview delay", "How long to rest on a tab before a card lists its panes.").u("ms").hidden(),
    // interface: Motion
    m("term.animations", "interface", "Motion", "Animations", "Animate panes and popovers."),
    m("term.reduced_motion", "interface", "Motion", "Reduce motion", "Turn animations off. Seyal also follows the system setting."),
    m("ui.sidebar_mode", "interface", "Sidebar", "Sidebar depth", "Tabs only, tabs with their panes, or every workspace with its tabs.").o(SIDEBAR_MODE).c(Control::Tiles).when("ui.tabs", &["sidebar"]),
    m("ui.right_panel_width", "interface", "Sidebar", "Right panel width", "Width of the right panel.").u("points").hidden(),
    m("ui.sidebar_width", "interface", "Sidebar", "Sidebar width", "Width of the expanded sidebar.").u("cells").pts(SIDEBAR_POINTS_PER_CELL).hidden(),
    m("ui.sidebar_padding", "interface", "Sidebar", "Sidebar padding", "Space at the sides of the sidebar rows.").u("pt").hidden(),
    m("ui.sidebar_spacing", "interface", "Sidebar", "Sidebar row spacing", "Space between sidebar rows.").u("pt").hidden(),
    m("ui.right_panel", "interface", "Sidebar", "Right panel", "Changed files, the folder, or agent activity. Closed until opened. Auto opens it when useful."),
    m("ui.agents_height", "interface", "Sidebar", "Agents section height", "Height of the Agents section under the tabs. Drag its divider to change it.").u("pt").hidden(),
    m("ui.agents_collapsed", "interface", "Sidebar", "Fold Agents", "Fold the Agents section to its header.").hidden(),
    // interface: Pane header
    m("ui.show_pane_header", "interface", "Pane header", "Show pane headers", "Show each pane's header and its controls."),
    m("ui.pane_header", "interface", "Pane header", "Pane header detail", "How much each pane header shows.").c(Control::Segmented),
    m("ui.pane_header_lines", "interface", "Pane header", "Pane header rows", "How many rows each pane header uses, 1 to 3.").u("rows").hidden(),
    m("ui.show_pane_cwd", "interface", "Pane header", "Show folder in pane details", "Show the working directory in pane details."),
    m("ui.show_process", "interface", "Pane header", "Show running program", "Show the name of the program running in a pane."),
    m("ui.show_process_icon", "interface", "Pane header", "Show program icon", "Show a coloured tile with a glyph for the program on sidebar rows and pane headers."),
    m("ui.process_icons_context", "interface", "Pane header", "Icon follows the folder", "Give an idle shell the tile of its project, such as Rust or Node.").hidden(),
    m("ui.show_pane_status", "interface", "Pane header", "Show status in pane headers", "Show each pane's verified agent status in its header."),
    m("ui.pane_signals", "interface", "Pane header", "Pane signals", "How a pane shows an agent needs you: header only, marked, or marked with a ring.").o(SIGNALS),
    // interface: Panes
    m("ui.pane_radius", "interface", "Panes", "Pane corner radius", "Roundness of pane corners.").u("pt"),
    m("ui.pane_gap", "interface", "Panes", "Pane gap", "Space between split panes.").u("pt"),
    m("ui.pane_padding", "interface", "Panes", "Pane padding", "Space between a pane's side edges and its text. The bottom keeps 4 less.").u("pt").hidden(),
    m("ui.window_inset", "interface", "Panes", "Window margin", "Margin around the panes so rounded window corners do not clip them. 0 turns it off.").u("pt").hidden(),
    m("ui.border_width", "interface", "Panes", "Border width", "Thickness of pane and sidebar borders.").u("pt").hidden(),
    m("ui.corner_radius", "interface", "Panes", "Control corner radius", "Roundness of selections and controls.").u("pt").hidden(),
    m("ui.font", "interface", "Panes", "Interface font", "The font for menus, labels and tabs. System, or family names separated by commas.").c(Control::Font).hidden(),
    m("ui.text_size", "interface", "Panes", "Interface text size", "Size of sidebar, tabs and dialogs. Does not change terminal text.").u("pt"),
    m("ui.zoom_base_font", "interface", "Panes", "Interface zoom base", "The terminal font size at which the interface has its normal size. Recorded when the window first runs.").u("pt").hidden(),
    // interface: Pointer
    m("term.focus_follows_pointer", "interface", "Pointer", "Focus follows pointer", "Focus the pane under the pointer when it moves."),
    // themes: one theme for light appearance and one for dark; the one for the appearance in
    // force is marked. A theme colours the sidebar, title bar, pane cards and the terminal.
    m("ui.appearance", "themes", "Theme", "Appearance", "Follow the system, or always use light or dark.").o(APPEARANCE),
    m("ui.light_palette", "themes", "Theme", "Theme for light appearance", "Used while appearance is light. Colours the whole app.").o(LIGHT_PALETTE).c(Control::Tiles),
    m("ui.dark_palette", "themes", "Theme", "Theme for dark appearance", "Used while appearance is dark. Colours the whole app.").o(DARK_PALETTE).c(Control::Tiles),
    // themes: Imported themes
    m("term.theme_file", "themes", "Imported themes", "Theme file", "Path to a colour theme file in a format Seyal can import.").c(Control::File).hidden(),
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
    m("term.line_height", "terminal", "Font", "Line height", "Row height as a percentage of the font's own.").u("%").hidden(),
    m("term.font_style", "terminal", "Font", "Font style", "Normal or italic terminal text.").hidden(),
    m("term.font_fallbacks", "terminal", "Font", "Backup fonts", "Fonts to try in order when the terminal font lacks a character. Separate them with commas.").c(Control::Chips).hidden(),
    m("term.font_ligatures", "terminal", "Font", "Ligatures", "Join characters such as -> into one symbol when the font supports it."),
    // terminal: Colours
    m("term.theme", "terminal", "Colours", "Terminal colours", "Which colours the terminal uses: the app theme unless set apart on purpose.").o(THEME).c(Control::Select).hidden(),
    // terminal: Cursor
    m("term.cursor_style", "terminal", "Cursor", "Cursor shape", "Shape of the text cursor."),
    m("term.cursor_blink", "terminal", "Cursor", "Blinking cursor", "Blink the text cursor."),
    // terminal: Scrollback
    m("term.scrollback_bytes", "terminal", "Scrollback", "Scrollback memory per pane", "Earlier output each pane keeps for scrolling back. The oldest goes first. Typical: 10 MB.").c(Control::Select).o(BYTES_SCROLLBACK),
    // terminal: Selection and paste
    m("term.copy_on_release", "terminal", "Selection and paste", "Copy on select", "Copy the selection to the clipboard as soon as you release the pointer."),
    m("term.paste_warning", "terminal", "Selection and paste", "Warn before risky paste", "Ask before pasting several lines or control characters.").o(&[("unsafe", "When risky"), ("never", "Never")]),
    m("terminal.image_paste", "terminal", "Selection and paste", "Paste images", "How an image on the clipboard is pasted into a pane.").c(Control::Select).hidden(),
    m("terminal.pane_env", "terminal", "Shell integration", "Pane environment", "Variables every new pane starts with, besides those each agent profile adds. The default makes agent tools show image previews.").hidden(),
    m("terminal.click_to_move_cursor", "terminal", "Selection and paste", "Click to move the cursor", "A plain click on the shell's command line moves the text cursor there."),
    m("term.option_as_alt", "terminal", "Keyboard", "Use Option as Alt", "On macOS, send Option as the terminal Alt modifier instead of composing characters."),
    // terminal: Shell integration
    m("terminal.shell_integration", "terminal", "Shell integration", "Shell integration", "Let zsh, bash and fish report prompts and results. Needed for command status."),
    // workspaces: New panes
    m("mux.cwd_inherit", "workspaces", "New panes", "New pane folder", "Where a new split or tab starts: your shell's default, or the folder of the pane it came from.").o(&[("none", "Shell default"), ("source", "Same as the source pane")]),
    // workspaces: Splits
    m("layout.autobalance", "workspaces", "Splits", "Keep panes balanced", "All tabs: share space equally after a split, close or move. A tab can differ (tab menu)."),
    m("mux.minimum_pane_cells", "workspaces", "Splits", "Smallest pane size", "A pane cannot be resized below this many columns and rows. Typical: 8.").u("cells").hidden(),
    m("mux.drop_preview_delay_ms", "workspaces", "Splits", "Drop preview delay", "How long a dragged pane rests over a spot before Seyal shows where it would land. Typical: 150 ms.").u("ms").hidden(),
    // workspaces: Zoom
    m("mux.zoom_focus", "workspaces", "Zoom", "Focus while zoomed", "What focusing another pane does while one is zoomed.").c(Control::Select),
    // shortcuts: Sequences
    m("keys.prefix", "shortcuts", "Sequences", "Sequence prefix", "Chord that starts a key sequence. Record one here; the config file can list several.").c(Control::Record).hidden(),
    m("keys.sequence_timeout_ms", "shortcuts", "Sequences", "Sequence timeout", "How long a started sequence waits for its next key. 0 waits until the next key or Escape.").u("ms").hidden(),
    m("keys.terminal_keys", "shortcuts", "Sequences", "Keys programs use", "Keys that programs in the terminal already use, as chord=what it does, separated by semicolons.").hidden(),
    m("keys.prefix_programs", "shortcuts", "Sequences", "Programs that keep the prefix", "Programs that get the prefix key when one runs in front in a pane, such as tmux.").hidden(),
    m("keys.prefix_on_server", "shortcuts", "Sequences", "Prefix on servers", "In panes on a server, send the prefix key to the server. Seyal cannot see what runs there."),
    m("keys.repeat_ms", "shortcuts", "Sequences", "Repeat window", "How long a repeatable binding stays armed after it ran. 0 never repeats.").u("ms").hidden(),
    // shortcuts: Command palette
    m("palette.favorite_key", "shortcuts", "Command palette", "Favorite key", "Chord that adds the selected palette command to Favorites, or takes it out.").c(Control::Record).hidden(),
    m("palette.actions_key", "shortcuts", "Command palette", "Row actions key", "Chord that opens the actions menu of the highlighted row in the palette and its lists. In a terminal pane the key still goes to the terminal.").c(Control::Record).hidden(),
    // agents: one switch. It writes the grant; the registration follows it (see integrations).
    m("mcp.grant", "agents", "Integration", "Integrate with installed agents", "Lets installed agents open panes, run commands and read output. Off stops them at their next request.").x("Agent tools on this machine can then use Seyal's actions through its tool server: observe panes, type into them, run tasks and change layout. Approvals, settings, secrets and tokens stay out of their reach, and every approval-gated action still asks you. Turning it off disconnects them at their next call and stops what they started."),
    m("agents.autodetect", "agents", "Agent panes", "Recognise agents in panes", "Notice an agent you start in a pane, so it shows its status and appears in the sidebar."),
    m("agents.auto_tab_cap", "agents", "Agent panes", "Panes per tab for new agents", "New agents split the pane until the tab holds this many, then open a tab. 0 never opens one."),
    m("agents.auto_scheme", "agents", "Agent panes", "Where new agents split", "Split the longer side of the focused pane, or follow the tab's own scheme.").o(&[("longest_side", "Longer side"), ("tab", "Tab scheme")]).hidden(),
    m("agents.min_pane_columns", "agents", "Agent panes", "Smallest tool pane width", "Applies to tool placement after a client reports the tab size. If a new agent pane is too narrow, the agent runs without a pane. Typical: 50.").u("columns").hidden(),
    m("agents.min_pane_lines", "agents", "Agent panes", "Smallest tool pane height", "Applies to tool placement after a client reports the tab size. If a new agent pane is too short, the agent runs without a pane. Typical: 10.").u("lines").hidden(),
    m("agents.approval_rules", "agents", "Agent panes", "Answer a child agent's prompts by rule", "Rules (JSON list) that answer an approval prompt of an agent started below another one, without asking. Everything else asks you.").hidden(),
    m("agents.command_path", "agents", "Agent panes", "Where to find agent programs", "Folders searched first for the program of an agent you start. Seyal also uses this app's folders and the ones your login shell reports.").hidden(),
    m("agents.spawn_max_children", "agents", "Limits for tools inside a pane", "Panes an agent may start", "Most panes a tool inside a pane may start below it. More needs your approval.").hidden(),
    m("agents.cross_workspace", "agents", "Limits for tools inside a pane", "Allow hand-offs to another folder", "A tool can request your approval to send a task to another folder. Turn this off to keep hand-offs within the sender's recorded folders.").hidden(),
    m("agents.max_parallel_turns", "agents", "Limits for tools inside a pane", "Tasks running at once", "Most tasks one orchestrating agent tree may have running at once. More needs your approval.").hidden(),
    m("agents.spawn_max_depth", "agents", "Limits for tools inside a pane", "Agent nesting depth", "Deepest spawn tree a tool may create. Deeper needs your approval.").hidden(),
    m("agent.human_grace_secs", "agents", "Limits for tools inside a pane", "Wait after you type", "Automation waits this long after you last typed.").u("s").hidden(),
    m("budget.run_tokens", "agents", "Usage budgets", "Token budget per run", "Input plus output tokens an agent may use for one run. 0 is no budget.").u("tokens").hidden(),
    m("budget.run_enforce", "agents", "Usage budgets", "When the run budget is reached", "Warn, ask before the next start, or refuse the next start. Running work is never ended.").o(&[("warn", "Warn"), ("ask", "Ask"), ("stop", "Stop")]).hidden(),
    m("budget.team_tokens", "agents", "Usage budgets", "Token budget per team", "Input plus output tokens an agent may use for one team. 0 is no budget.").u("tokens").hidden(),
    m("budget.team_enforce", "agents", "Usage budgets", "When the team budget is reached", "Warn, ask before the next start, or refuse the next start. Running work is never ended.").o(&[("warn", "Warn"), ("ask", "Ask"), ("stop", "Stop")]).hidden(),
    m("budget.day_tokens", "agents", "Usage budgets", "Token budget per day", "Input plus output tokens an agent may use for one day. 0 is no budget.").u("tokens").hidden(),
    m("budget.day_enforce", "agents", "Usage budgets", "When the day budget is reached", "Warn, ask before the next start, or refuse the next start. Running work is never ended.").o(&[("warn", "Warn"), ("ask", "Ask"), ("stop", "Stop")]).hidden(),
    m("mcp.profile", "agents", "Tool server", "Tools offered to agents", "Offer agents a short curated set of Seyal's actions, or every action.").o(&[("curated", "Short list"), ("full", "Everything")]).hidden(),
    m("integrations.auto_register", "agents", "Tool server", "Register with agent tools", "On start, register Seyal's tool server with the agent tools you have installed, while the integration is on.").hidden(),
    m("integrations.auto_register_status", "agents", "Tool server", "Last tool registration", "What the latest automatic registration reported. A record, not a preference.").c(Control::ReadOnly).hidden(),
    m("agent.report_ttl_secs", "agents", "Agent state and hooks", "How long an agent's own report counts", "How long what an agent reports about itself outranks what Seyal sees. Typical: 2 minutes.").u("s").hidden(),
    m("agents.failed_turn_grace_secs", "agents", "Agent state and hooks", "Time to recover a failed turn", "A settled terminal-agent failure without a result has this long to recover before its task ends. Set to zero to end the task immediately.").u("s").hidden(),
    m("agent.wait_max_secs", "agents", "Agent state and hooks", "Longest an approval keeps an agent waiting", "After this long with no answer, an agent stops showing as waiting. Typical: 15 minutes.").u("s").hidden(),
    m("agent.draft_wait_secs", "agents", "Agent state and hooks", "How long your unsent draft holds queued text", "Text queued for an agent waits while you have an unsent draft in its input. After this long its task shows it is waiting for you. Nothing is typed meanwhile. Typical: 2 minutes.").u("s").hidden(),
    m("agent.task_wait_secs", "agents", "Agent state and hooks", "How long a task waits for its agent", "A task or handover waits this long for its agent to take the text, and one await call waits at most this long. When it runs out the task shows it timed out; the work already started is not stopped. A call can set its own. Typical: 10 minutes.").u("s").hidden(),
    m("runs.enabled", "agents", "Run history", "Save run history", "Keep private, bounded run metadata for new agent sessions. Turning this off keeps new runs in memory.").x("Seyal saves private run identities and activity metadata across restarts. Turning this off keeps future runs in memory and leaves existing archives intact.").hidden(),
    m("runs.save_text", "agents", "Run history", "Save redacted prompt and reply excerpts", "Retain up to 500 characters of each submitted prompt or reported reply. Never store screen or transcript text here.").x("The local run history may contain private text from future prompts and reported replies. Review the redacted excerpts before sharing any export.").hidden(),
    m("runs.git_evidence", "agents", "Run history", "Retain Git evidence", "Keep local Git snapshots under private run refs for verified repositories. This may retain uncommitted files until pruned.").x("Seyal writes Git objects and private refs in verified local repositories. These can retain uncommitted and untracked files. Pruning removes the refs, and Git controls when their objects disappear.").hidden(),
    m("runs.max_age_days", "agents", "Run history", "Run history age in days", "Unpinned ended runs older than this are candidates for pruning.").hidden(),
    m("runs.max_records", "agents", "Run history", "Run history count", "Keep this many recent runs when pruning. Live and pinned runs are always protected.").hidden(),
    m("runs.max_bytes", "agents", "Run history", "Run history bytes", "Limit retained run metadata to this many bytes when pruning. Live and pinned runs count but stay protected. Git object sizes are separate.").hidden(),
    m("runs.quiet_secs", "agents", "Run history", "Quiet run notice in seconds", "Flag a working run after this long without new activity. No action is taken on its behalf.").hidden(),
    m("agent.settle_ms", "agents", "Agent state and hooks", "How long a recognised prompt takes to settle", "A recognised idle prompt counts as idle after the screen has stopped changing for this long. Unrecognised output stays unknown. Typical: 1500 ms.").u("ms").hidden(),
    m("agent.hook_post_tool", "agents", "Agent state and hooks", "Clear answered approvals sooner", "Clears answered approvals at once. Costs one extra process per tool call.").hidden(),
    m("agents.detect_interval_ms", "agents", "Agent state and hooks", "How often to look for agents", "How often Seyal checks for newly started agents. 0 turns automatic detection off. Typical: 1000 ms.").u("ms").hidden(),
    m("activity.max_items", "agents", "Agent state and hooks", "Most background items listed", "The most agents and background programs listed at once. Typical: 100.").hidden(),
    m("activity.min_age_secs", "agents", "Agent state and hooks", "Seconds before a program counts as running", "How long a program runs before it is listed, so quick commands do not flicker. Typical: 2.").hidden(),
    m("activity.show_args", "agents", "Agent state and hooks", "Show full commands in background activity", "Show a program's whole command line, passwords masked, not only its name.").hidden(),
    // browser: what agents drive
    m("browser.executable", "browser", "Agent browser", "Browser program", "The Chromium-based browser agents drive: a program name or a full path. Empty finds one for you.").c(Control::Select).src("browsers"),
    m("browser.headed", "browser", "Agent browser", "Show the browser window", "Open agent browsers as visible windows. Off runs them without a window."),
    m("browser.max_instances", "browser", "Agent browser", "Most browsers at once", "How many agent browsers may be open together. Typical: 4.").hidden(),
    // notifications: Toasts
    m("ui.attention_snooze_minutes", "notifications", "Toasts", "Snooze length", "How long Snooze hides a pane's outcome, in minutes.").u("min").hidden(),
    m("ui.away_minutes", "notifications", "Toasts", "While you were away", "After this long away, a card shows what happened. 0 turns it off. Typical: 30 minutes.").u("min"),
    m("ui.toasts", "notifications", "Toasts", "Pop-up notices", "Important: errors and agents that need you. All adds finished agents. Off: centre only.").o(&[("all", "All"), ("important", "Important only"), ("off", "Off")]),
    m("notify.position", "notifications", "Toasts", "In-app alert corner", "Corner where in-app alerts appear.").o(&[("top_right", "Top right"), ("top_left", "Top left"), ("bottom_right", "Bottom right"), ("bottom_left", "Bottom left")]).c(Control::Tiles),
    // notifications: Alert routing
    m("notify.channel", "notifications", "Alert routing", "Where alerts appear", "For agents that finished or need you.").o(CHANNEL).c(Control::Select),
    m("notify.delay_ms", "notifications", "Alert routing", "Alert delay", "Wait before showing an alert. It is dropped if you saw the pane meanwhile.").u("ms").hidden(),
    m("notify.subagents", "notifications", "Alert routing", "Sub-agent alerts", "Whether sub-agents raise their own alerts.").o(&[("suppress", "Hide"), ("show", "Show")]),
    m("notify.show_words", "notifications", "Alert routing", "Show the words in notifications", "Turn it off before you share your screen."),
    // notifications: Sounds
    m("notify.sound_done", "notifications", "Sounds", "Sound when an agent finishes", "Sound name. Empty is silent.").c(Control::Select).src("sounds"),
    m("notify.sound_request", "notifications", "Sounds", "Sound when an agent needs you", "Sound name. Empty is silent.").c(Control::Select).src("sounds"),
    // notifications: Terminal bell
    m("term.bell", "notifications", "Terminal bell", "Terminal bell", "How a bell from a program is announced.").c(Control::Select),
    m("term.bell_min_interval_ms", "notifications", "Terminal bell", "Shortest time between bells", "A session announces its bell at most this often. Typical: 1000 ms.").u("ms").hidden(),
    // privacy: Timeline
    m("timeline.states", "privacy", "Timeline", "Record state changes", "Remember each pane's state changes, in memory only. No screen content.").x("Seyal remembers each pane's state changes in memory, up to the age you choose, so you and agents can see what happened. It records no screen content, writes nothing to disk, and a restart empties it."),
    m("timeline.snapshots", "privacy", "Timeline", "Screen history", "Keep masked pictures of pane screens in memory. Gone after a restart.").x("Seyal keeps masked pictures of pane screens in memory, up to the age you choose. Any agent or tool allowed to read a pane can read them, including a secret that was on screen and has since been cleared. Nothing is written to disk, and a restart empties them."),
    m("timeline.scope", "privacy", "Timeline", "Panes to record", "Record panes that have an agent, or every pane.").o(&[("agents", "Agent panes"), ("all", "Every pane")]),
    m("timeline.max_age_mins", "privacy", "Timeline", "Keep history for", "Older state changes and screens are deleted automatically.").o(HISTORY_AGE).u("minutes").c(Control::Select),
    // privacy: Remote input
    m("clipboard.remote_write", "privacy", "Remote input", "Let remote programs set the clipboard", "Allow clipboard writes that come from a remote host."),
    // advanced: Timeline limits
    m("timeline.snapshot_interval_secs", "advanced", "Timeline limits", "Shortest time between saved screens", "While a pane's screen keeps changing, Seyal saves it at most this often. Typical: 10 seconds.").u("s"),
    m("timeline.pane_bytes", "advanced", "Timeline limits", "History memory per pane", "The most memory one pane's history may use. The oldest saved screens go first. Typical: 4 MB.").c(Control::Select).o(BYTES_PANE),
    m("timeline.total_bytes", "advanced", "Timeline limits", "History memory, all panes", "The most memory all saved history may use. The oldest goes first. Typical: 32 MB.").c(Control::Select).o(BYTES_TOTAL),
    // advanced: Remote and jobs
    m("core.max_sessions", "advanced", "Service limits", "Most sessions", "Most terminal sessions the service holds at once. More are refused as busy. Applies to the next session started.").hidden(),
    m("core.max_connections", "advanced", "Service limits", "Most connections", "Most client connections the service holds at once. More are refused as busy. Applies to the next connection.").hidden(),
    m("core.max_waiting", "advanced", "Service limits", "Most waiting requests", "Most requests that wait for an event, a screen change or a timeout at once. More are refused as busy. Applies to new connections.").hidden(),
    m("remote.activity_max_bytes", "advanced", "Remote and jobs", "Keep remote activity up to", "Largest size of the local record of what ran on other machines; the oldest entries go first. Typical: 4 MB.").u("bytes").hidden(),
    m("remote.transfer_max_bytes", "advanced", "Remote and jobs", "Largest file to upload or download", "A larger file is refused before anything is sent. Typical: 4 GB, the most one transfer can move.").u("bytes").hidden(),
    m("remote.activity_max_days", "advanced", "Remote and jobs", "Keep remote activity for", "Days the local record of what ran on other machines keeps an entry. Typical: 90 days.").u("days").hidden(),
    m("remote.stale_secs", "advanced", "Remote and jobs", "Mark a remote host stale after", "A remote host not heard from for this long is shown as stale. Typical: 1 minute.").u("s").hidden(),
    m("remote.ssh_config_path", "advanced", "Configuration file only", "SSH config to import from", "The OpenSSH config file that Import from SSH config reads. Empty uses ~/.ssh/config.").f(),
    m("kube.kubectl_path", "advanced", "Kubernetes", "kubectl program", "The kubectl Seyal runs to list Kubernetes contexts. It reads local files only and never calls a cluster.").hidden(),
    m("kube.kubeconfig", "advanced", "Kubernetes", "Kubeconfig files", "Kubeconfig files to read, separated by colons. Empty uses KUBECONFIG, else ~/.kube/config.").hidden(),
    m("kube.tools", "advanced", "Kubernetes", "Kubernetes tools", "Programs whose context Seyal reads when one runs in a pane. Separate them with commas.").hidden(),
    m("kube.exec_shell", "advanced", "Kubernetes", "Pod shell command", "The command a pod shell pane runs when none is given, split on spaces. The default is sh.").hidden(),
    m("kube.context_env", "advanced", "Kubernetes", "Context variables", "Environment variables that name the context in your setup, separated by commas.").hidden(),
    m("remote.ssh_key_dir", "advanced", "Remote and jobs", "SSH key folder", "The folder Seyal lists SSH keys from. Seyal never opens a private key.").hidden(),
    m("remote.ssh_keygen_path", "advanced", "Remote and jobs", "ssh-keygen program", "The ssh-keygen Seyal runs to describe keys and to create one in a pane.").hidden(),
    m("remote.ssh_copy_id_path", "advanced", "Remote and jobs", "ssh-copy-id program", "The ssh-copy-id Seyal runs in a pane to install a public key on a saved host, after showing the command. Without it, a short sh command through ssh is used.").hidden(),
    m("remote.ssh_add_path", "advanced", "Remote and jobs", "ssh-add program", "The ssh-add Seyal runs to list agent keys and to add one in a pane.").hidden(),
    m("jobs.retention_secs", "advanced", "Remote and jobs", "Keep finished jobs for", "How long a finished job and its log are kept. A job can set its own time. Typical: 1 hour.").u("s").hidden(),
    // advanced: Configuration file only
    m("update.release_source", "advanced", "Configuration file only", "Update address", "The https address Seyal checks for newer releases. Empty uses the project's GitHub releases.").f(),
    m("ui.process_icons", "advanced", "Configuration file only", "Program icons", "Change the glyph and colour for a program: glyph, #RRGGBB colour and names, entries split by semicolons.").f(),
    m("workspace.name_adjectives", "advanced", "Configuration file only", "Workspace name adjectives", "Words for generated workspace names such as quiet-harbor. Separate them with commas.").f(),
    m("workspace.name_nouns", "advanced", "Configuration file only", "Workspace name nouns", "Words for generated workspace names such as quiet-harbor. Separate them with commas.").f(),
    m("palette.favorites", "advanced", "Configuration file only", "Palette favorites", "Commands listed first in the command palette, as action ids separated by commas.").f(),
    m("ui.sidebar_row", "advanced", "Configuration file only", "Sidebar row text", "What each row of the sidebar.rows action says for other clients. Seyal's own sidebar does not use it.").f().hidden(),
    m("term.title_template", "advanced", "Configuration file only", "Pane title text", "What a pane's title says. Use {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab}, {host}.").f(),
    m("mux.column_presets", "advanced", "Configuration file only", "Column widths to cycle through", "Widths, 0.2 to 1.0 of the tab, that cycle-columns steps through. Separate them with commas.").f(),
    m("term.font_fallback", "advanced", "Configuration file only", "Extra font", "One more font to try for characters the terminal font lacks.").f(),
    m("ui.project_markers", "advanced", "Configuration file only", "Project marker names", "Names, separated by commas, that mark a project's top folder. A tab you have not renamed is named after it.").f(),
    m("ui.remote_programs", "advanced", "Configuration file only", "Programs that open another machine", "Programs that, when running in front of a pane's shell, show the pane as remote. Separate them with commas.").f(),
    m("agents.wrappers", "advanced", "Configuration file only", "Extra programs that start agents", "Launcher programs that start an agent, so Seyal still recognises it. Separate them with commas.").f(),
    m("activity.ignore", "advanced", "Configuration file only", "Programs to leave out of background activity", "Programs Activity skips. Separate with commas. Your list replaces the default.").f(),
    m("state.backup_days", "advanced", "Configuration file only", "Keep old file copies for", "Old copies of saved files are removed after this many days. 0 keeps them. Typical: 90.").u("days").f(),
    m("env.refused_names", "advanced", "Configuration file only", "Variables panes may not set", "Extra names a pane or workspace may not set, separated by commas. End one with * for a prefix.").f(),
    m("mcp.tools_allow", "advanced", "Configuration file only", "Extra tools to offer", "Actions to add to the short list, separated by commas. Changes the list, not what agents may call.").f(),
    m("mcp.tools_deny", "advanced", "Configuration file only", "Tools to hide", "Tools to hide from the list agents see, separated by commas. Not a block on calling them.").f(),
    m("browser.extra_args", "advanced", "Configuration file only", "Extra browser options", "Extra options for the agent browser, separated by spaces. For example, a proxy or a window size.").f(),
    m("browser.allowed_schemes", "advanced", "Configuration file only", "Addresses the agent browser may open", "Address kinds the agent browser may load, such as http and https. Add file for local files.").f(),
    m("term.theme_mode", "advanced", "Configuration file only", "Terminal theme follows", "Light or dark switches terminal themes with the appearance. The default names keep the app theme.").o(&[("fixed", "One theme"), ("auto", "Light or dark")]).f(),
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
        list.push((
            default.clone(),
            format!("{} (default)", derived_label(&default)),
        ));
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
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "aiff" | "aif" | "wav" | "caf" | "ogg" | "oga" | "mp3"
                )
            });
            if let (true, Some(stem)) = (sound, path.file_stem().and_then(|s| s.to_str()))
                && !names.iter().any(|n| n == stem)
            {
                names.push(stem.to_owned());
            }
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    names
        .into_iter()
        .map(|n| (n.clone(), derived_label(&n)))
        .collect()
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
        "placement": m.filter(|m| !m.placement.is_empty()).map(|m| m.placement.iter().map(|p| json!({
            "id": p.id,
            "label": p.label,
            "sets": p.sets.iter().map(|(k, v)| json!({"key": k, "value": v})).collect::<Vec<_>>(),
            "matches": p.matches.iter().map(|all| all.iter().map(|(k, v)| json!({"key": k, "value": v})).collect::<Vec<_>>()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>()),
        "hidden": m.is_some_and(|m| m.hidden),
        "points_per_unit": m.map_or(0.0, |m| m.points_per_unit),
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
    const CONFIG_ONLY: [&str; 23] = [
        "state.backup_days",
        "remote.ssh_config_path",
        "env.refused_names",
        "update.release_source",
        "palette.favorites",
        "ui.process_icons",
        "workspace.name_adjectives",
        "workspace.name_nouns",
        "ui.sidebar_row",
        "term.title_template",
        "mux.column_presets",
        "term.font_fallback",
        "ui.project_markers",
        "ui.remote_programs",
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
                    let accepted: Vec<&str> = c
                        .iter()
                        .copied()
                        .filter(|v| !older_term_theme(e.key, v))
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
    fn every_pack_switch_says_what_turning_it_on_means() {
        for d in DEFS.iter().filter(|d| d.key.starts_with("packs.")) {
            let p = presentation(d);
            assert!(
                p["consequence"].as_str().is_some_and(|c| c.len() >= 40),
                "{} needs a consequence in META",
                d.key
            );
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
            assert!(
                per_section.contains_key(*id),
                "the {label} page has no setting"
            );
        }
        assert_eq!(
            META.len(),
            DEFS.len(),
            "META and DEFS list the same settings"
        );
    }

    #[test]
    fn sections_are_clustered_in_order() {
        let clusters: Vec<u8> = SECTIONS.iter().map(|s| s.3).collect();
        assert!(clusters.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(SECTIONS.len(), 11);
        assert_eq!(SECTIONS[10].0, "advanced");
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
            [
                ("/bin/zsh".into(), "zsh".into()),
                ("/bin/bash".into(), "bash".into())
            ]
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
            [
                ("glass".into(), "Glass".into()),
                ("Pop".into(), "Pop".into())
            ]
        );
        assert_eq!(
            program_label(std::path::Path::new(
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
            )),
            "Google Chrome"
        );
        assert_eq!(
            program_label(std::path::Path::new("/usr/bin/chromium")),
            "chromium"
        );
        // The list starts with the empty value and holds the setting's default.
        let d = DEFS.iter().find(|d| d.key == "notify.sound_done").unwrap();
        let list = discovered(d, "sounds");
        assert_eq!(list[0].0, "");
        assert!(list.iter().any(|(v, _)| v == "chime"));
    }

    /// `term.theme` still reads the values older versions wrote (they mean `app`) but does not
    /// offer them.
    fn older_term_theme(key: &str, value: &str) -> bool {
        key == "term.theme" && matches!(value, "auto" | "dark" | "light")
    }

    #[test]
    fn the_sidebar_depth_offers_three_tiles_and_each_round_trips() {
        let d = DEFS.iter().find(|d| d.key == "ui.sidebar_mode").unwrap();
        let o = options_for(d, meta(d.key));
        let values: Vec<&str> = o.iter().filter_map(|v| v["value"].as_str()).collect();
        assert_eq!(values, ["tabs", "panes", "workspaces"]);
        assert_eq!(o[2]["label"], "Workspaces & tabs");
        assert_eq!(meta(d.key).unwrap().control, Some(Control::Tiles));
        for v in values {
            crate::settings::validate(d, &json!(v)).unwrap();
        }
    }

    #[test]
    fn choice_options_cover_every_choice() {
        for d in DEFS {
            if let Kind::Choice(c) = d.kind {
                let o = options_for(d, meta(d.key));
                let legacy = c.iter().filter(|v| older_term_theme(d.key, v)).count();
                assert_eq!(o.len() + legacy, c.len(), "{}", d.key);
            }
        }
    }

    #[test]
    fn a_placement_control_only_writes_and_matches_valid_values() {
        let with: Vec<&Meta> = META.iter().filter(|m| !m.placement.is_empty()).collect();
        assert!(!with.is_empty());
        for m in with {
            for p in m.placement {
                let pairs = p.sets.iter().chain(p.matches.iter().flat_map(|a| a.iter()));
                for (key, value) in pairs {
                    let d = DEFS.iter().find(|d| d.key == *key).expect(key);
                    crate::settings::validate(d, &json!(value))
                        .unwrap_or_else(|e| panic!("{key}: {e}"));
                }
                assert!(!p.matches.is_empty(), "{} has no state it stands for", p.id);
            }
        }
    }

    #[test]
    fn no_setting_is_listed_that_nothing_reads() {
        // These were offered in the window but no client acted on them.
        for key in ["ui.swipe", "ui.pinch_zoom"] {
            assert!(!DEFS.iter().any(|d| d.key == key), "{key}");
            assert!(meta(key).is_none(), "{key}");
        }
    }

    #[test]
    fn the_sidebar_width_presentation_carries_points_per_step() {
        let d = DEFS.iter().find(|d| d.key == "ui.sidebar_width").unwrap();
        let p = presentation(d);
        assert_eq!(p["unit"], "cells");
        assert!((p["points_per_unit"].as_f64().unwrap() - 174.0 / 28.0).abs() < 1e-4);
    }
}
