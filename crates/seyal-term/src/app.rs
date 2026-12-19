#[path = "app/accessibility.rs"]
mod accessibility;
#[cfg(test)]
#[path = "app/accessibility_tests.rs"]
mod accessibility_tests;
#[path = "agent_form.rs"]
mod agent_form;
#[path = "agent_ui.rs"]
mod agent_ui;
#[path = "appearance.rs"]
mod appearance;
#[path = "approval.rs"]
mod approval;
#[path = "backend.rs"]
mod backend;
#[cfg(feature = "embedded")]
#[path = "bench.rs"]
mod bench;
#[path = "chrome.rs"]
mod chrome;
#[cfg(test)]
#[path = "app/command_tests.rs"]
mod command_tests;
#[path = "commands.rs"]
mod commands;
#[cfg(test)]
#[path = "app/compat_tests.rs"]
mod compat_tests;
#[path = "app/compose.rs"]
mod compose;
#[cfg(test)]
#[path = "app/compose_tests.rs"]
mod compose_tests;
#[path = "confirm.rs"]
mod confirm;
#[path = "app/confirm_flow.rs"]
mod confirm_flow;
#[path = "confirm_generic.rs"]
mod confirm_generic;
#[path = "damage.rs"]
mod damage;
#[cfg(feature = "embedded")]
#[path = "diagnostics.rs"]
mod diagnostics;
mod dispatch;
#[path = "dragpos.rs"]
mod dragpos;
#[path = "dropfiles.rs"]
mod dropfiles;
#[path = "app/events.rs"]
mod events;
#[path = "failed_marks.rs"]
mod failed_marks;
#[path = "app/folder_picker.rs"]
mod folder_picker;
#[path = "form.rs"]
mod form;
#[path = "form_build.rs"]
mod form_build;
#[path = "gpu.rs"]
mod gpu;
#[path = "health_banner.rs"]
mod health_banner;
#[path = "app/hints.rs"]
mod hints;
#[path = "app/hover_card.rs"]
mod hover_card;
#[path = "input.rs"]
mod input;
#[cfg(test)]
#[path = "app/key_tests.rs"]
mod key_tests;
#[path = "app/keyboard.rs"]
mod keyboard;
#[path = "keys.rs"]
mod keys;
#[path = "kit.rs"]
mod kit;
#[path = "app/launch.rs"]
mod launch;
#[path = "app/layout_boot.rs"]
mod layout_boot;
#[path = "links.rs"]
mod links;
#[path = "macos_menu.rs"]
mod macos_menu;
// Platform-neutral on purpose: another platform's menu bar can render the same model. Only the
// macOS renderer (`macos_menu.rs`) uses it today.
#[path = "connections.rs"]
mod connections;
#[cfg(target_os = "macos")]
#[path = "macos_status.rs"]
mod macos_status;
#[cfg(target_os = "macos")]
#[path = "app/menu_actions.rs"]
mod menu_actions;
#[path = "menu_glyphs.rs"]
mod menu_glyphs;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[path = "menu_model.rs"]
mod menu_model;
#[cfg(all(test, target_os = "macos"))]
#[path = "app/menu_tests.rs"]
mod menu_tests;
#[path = "motion.rs"]
#[allow(
    dead_code,
    reason = "durations and accessors for the selection lens, which adopts them next"
)]
mod motion;
#[path = "app/mouse.rs"]
mod mouse;
#[cfg(test)]
#[path = "app/mouse_tests.rs"]
mod mouse_tests;
#[path = "notices.rs"]
mod notices;
#[cfg(feature = "embedded")]
#[path = "notify.rs"]
mod notify;
#[path = "app/overlay_rows.rs"]
mod overlay_rows;
#[path = "app/overlays.rs"]
mod overlays;
#[path = "palette.rs"]
mod palette;
#[cfg(test)]
#[path = "app/palette_flow_tests.rs"]
mod palette_flow_tests;
#[path = "app/palette_input.rs"]
mod palette_input;
#[path = "palette_rows.rs"]
mod palette_rows;
#[path = "pane_close.rs"]
mod pane_close;
#[path = "app/pane_close_flow.rs"]
mod pane_close_flow;
#[cfg(test)]
#[path = "app/pane_close_tests.rs"]
mod pane_close_tests;
#[path = "panel_ctl.rs"]
mod panel_ctl;
#[cfg(test)]
#[path = "app/panel_tests.rs"]
mod panel_tests;
#[path = "panels.rs"]
mod panels;
#[path = "app/param_cache.rs"]
mod param_cache;
#[path = "paste_card.rs"]
mod paste_card;
#[path = "place.rs"]
mod place;
#[path = "popover.rs"]
mod popover;
#[path = "process_glyph.rs"]
mod process_glyph;
#[path = "process_manifest.rs"]
mod process_manifest;
#[path = "process_tile.rs"]
mod process_tile;
#[path = "quit.rs"]
mod quit;
#[path = "app/quit_flow.rs"]
mod quit_flow;
#[cfg(test)]
#[path = "app/quit_tests.rs"]
mod quit_tests;
#[path = "request_card.rs"]
mod request_card;
#[path = "request_layout.rs"]
mod request_layout;
#[path = "app/request_ui.rs"]
mod request_ui;
#[cfg(test)]
#[path = "app/request_ui_tests.rs"]
mod request_ui_tests;
#[path = "requests.rs"]
mod requests;
#[path = "scene.rs"]
mod scene;
#[path = "service.rs"]
mod service;
#[path = "app/settings.rs"]
mod settings;
mod settings_sheet;
#[cfg(test)]
#[path = "app/signal_tests.rs"]
mod signal_tests;
#[path = "snapshot.rs"]
mod snapshot;
#[cfg(feature = "embedded")]
#[path = "app/snapshot_cli.rs"]
mod snapshot_cli;
#[path = "tab_jump.rs"]
mod tab_jump;
#[path = "tabstrip.rs"]
mod tabstrip;
#[path = "text_safe.rs"]
mod text_safe;
#[path = "tile_context.rs"]
mod tile_context;
#[path = "tokens.rs"]
mod tokens;
#[cfg(test)]
#[path = "app/ui_tests.rs"]
mod ui_tests;
#[path = "update.rs"]
mod update;
#[path = "wake.rs"]
mod wake;
#[cfg(feature = "embedded")]
#[path = "windows.rs"]
mod windows;
#[path = "workspaces.rs"]
mod workspaces;
use self::accessibility::*;
use self::appearance::{Appearance, PaneSignals};
use self::backend::Backend;
#[cfg(feature = "embedded")]
use self::bench::{run_bench, screen_contains};
use self::chrome::{ChromeColors, PaneControl, Tool, Toolbar};
use self::commands::{FindState, HoverLink, TabDrag};
use self::dispatch::{DeferredInput, Dispatch, FocusTarget, InputTransition};
use self::keyboard::*;
pub(crate) use self::launch::run;
use self::mouse::*;
use self::overlays::*;
use self::palette::{action_matches, rank_actions};
use self::popover::{SessionTarget, draw_overlay, filtered_session_tabs, session_switcher_hits};
#[cfg(test)]
use self::requests::approval_key_enabled;
use self::requests::{answer_enabled, approval_answer, shown_at_after_refresh};
use self::scene::{Geometry, PaneGeometry, Point, Rect, TITLE_HEIGHT, contains};
use self::settings::*;
use self::snapshot::{ScreenshotRequest, window_metadata};
#[cfg(feature = "embedded")]
use self::snapshot::{SnapshotSocket, register_screenshot, write_snapshot};
#[cfg(feature = "embedded")]
use self::snapshot_cli::*;
use crate::perf;
use crate::trace;
use accesskit::{
    Action, Invalid, Live, Node, NodeId, Role, TextPosition, TextSelection, TreeId, TreeInfo,
    TreeUpdate,
};
#[cfg(feature = "embedded")]
use gpu::create_headless;
use gpu::{
    FrameAnimation, FrameTexture, GpuPainter, ImageDraw, LensKind, Motion, POPOVER_TRAVEL, UiScene,
    WindowGpu,
};
use input::key_press;
use serde_json::{Value, json};
#[cfg(feature = "embedded")]
use seyal_client::Client;
use seyal_client::screen_client::ImageFetch;
#[cfg(feature = "embedded")]
use seyal_core::{runtime::Runtime, session::Session};
use seyal_protocol::screen::{
    Cell, CursorStyle, Key, KeyPress, MouseButton as CoreMouseButton, Screen, Theme,
};
#[cfg(feature = "embedded")]
use std::sync::Mutex;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::{
    application::ApplicationHandler,
    event::{ElementState, Ime, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key as WinitKey, ModifiersState, NamedKey},
    window::{Window, WindowId},
};
#[derive(Clone, Debug, PartialEq, Eq)]
struct ParamField {
    name: String,
    optional: bool,
    hint: Option<String>,
}

#[derive(Clone)]
struct PaneView {
    pane: String,
    session: String,
    rect: [f32; 4],
    /// Popped out of the tiling: drawn as a card above the tiles, at `rect` (Core's fractions).
    floating: bool,
}
/// A floating card being moved or resized by the pointer.
struct FloatDrag {
    pane: String,
    grab: mouse::FloatGrab,
    /// The pointer when the press landed, in points.
    origin: Point,
    /// The card's fractions of the pane grid when the press landed.
    start: [f32; 4],
    moved: bool,
}
/// How many panes a tab's split tree (Core's JSON node) holds.
fn tree_pane_count(node: &Value) -> usize {
    match node["type"].as_str() {
        Some("pane") => 1,
        Some("split") => tree_pane_count(&node["a"]) + tree_pane_count(&node["b"]),
        _ => 0,
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DividerAxis {
    Vertical,
    Horizontal,
}
#[derive(Clone)]
struct DividerHit {
    pane: String,
    axis: DividerAxis,
    percent: u8,
    available_cells: u16,
    position: f32,
}
struct DividerDrag {
    hit: DividerHit,
    origin: f32,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Overlay {
    None,
    Palette,
    Attention,
    Keymap,
    Search,
    Hints,
    Sessions,
    Find,
    /// The confirmation card for a destructive action (`App::confirm`).
    Confirm,
    /// The "Close Seyal?" dialog (`App::quit`).
    Quit,
    /// The bell's list: agents that need a person or finished.
    Bell,
    /// The risky paste prompt (`App::paste_summary`).
    Paste,
    WorkspaceMenu,
    /// The Settings sheet (`App::settings_sheet`).
    Settings,
    /// The title-bar workspace dropdown (`workspaces`).
    Workspaces,
    /// The Connections popover from the sidebar footer (`connections`).
    Connections,
}
const DEFAULT_WORKSPACE_NAME: &str = "Workspace";

/// A stand-in for the search service in tests: the request in, the reply out.
type PaletteHook = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

/// The command a person chose while its form is still being prepared.
struct PendingForm {
    id: u64,
    name: String,
    row: Value,
    from_list: bool,
}

enum UserEvent {
    ActionComplete(String, Value),
    /// A palette search finished on its worker.
    PaletteReady,
    /// The settings window's page data (shortcuts, agent programs) arrived on its worker.
    SettingsReady,
    /// Open the folder chooser for this form field.
    ChooseFolder(usize),
    LayoutReady(u64, Option<Value>),
    TabReady(u64, backend::CallResult, Option<Value>),
    FocusReady(FocusTarget, backend::CallResult, Option<Value>),
    PasteReady(String, Option<String>, backend::CallResult),
    InputError(u64, String),
    ResizeReady(String, String, (u16, u16), (u32, u32), bool),
    ThemeFailed(String),
    SizingTaken,
    FilesReady(String, backend::CallResult),
    AgentsReady(Value, Value),
    /// The changes of a repository, read off the UI thread.
    PanelChanges(String, Value),
    PanelState(Value),
    /// A folder's project marker was looked up off the UI thread (`None`: no marker).
    TileContext(String, Option<String>),
    Health(Option<Value>),
    /// The service was stopped on purpose; there is nothing left to show.
    ServiceStopped,
    RuntimeEvents(Value),
    SessionOutput,
    Screenshot(ScreenshotRequest),
    #[cfg(feature = "embedded")]
    ServerNotice(String),
    #[cfg(feature = "embedded")]
    IntegrationFinished {
        newly_registered: bool,
        status: String,
    },
    Accessibility(accesskit_winit::Event),
    /// An item of the macOS app menu was chosen.
    #[cfg(target_os = "macos")]
    Menu(menu_model::MenuAction),
}
impl From<accesskit_winit::Event> for UserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Accessibility(event)
    }
}
struct App {
    /// What each folder holds, for the tile of a shell at its prompt.
    tile_context: tile_context::Cache,
    proxy: Option<EventLoopProxy<UserEvent>>,
    event_worker_running: Arc<AtomicBool>,
    window: Option<Arc<Window>>,
    gpu: Option<WindowGpu>,
    accessibility: Option<accesskit_winit::Adapter>,
    accessibility_ids: AccessibilityIds,
    rt: Backend,
    input_dispatch: Option<Dispatch>,
    tab_dispatch: Option<Dispatch>,
    action_dispatch: Option<Dispatch>,
    resize_dispatch: Option<Dispatch>,
    resizes_pending: HashSet<String>,
    input_epoch: Arc<std::sync::atomic::AtomicU64>,
    input_seen_epoch: u64,
    layout_serial: u64,
    layout_pending: bool,
    layout_dirty: bool,
    input_transition: InputTransition,
    /// The window's link to a service: what it tells it, and what it can be asked to render.
    #[cfg(feature = "embedded")]
    link: Option<WindowLink>,
    seen_restarts: u64,
    modifiers: ModifiersState,
    wheel_remainder: mouse::WheelRemainder,
    cell: (f32, f32),
    views: Vec<PaneView>,
    focused: String,
    tab: String,
    workspace: String,
    screen: Option<Screen>,
    generation: Vec<(String, u64)>,
    pane_sizes: HashMap<String, (u16, u16)>,
    force_dirty: bool,
    /// Inline images in view, and whether some still wait for their pixels.
    images: Vec<ImageDraw>,
    images_pending: bool,
    pending_requests: Vec<Value>,
    /// How many requests wait for a person in all (`pending_requests` holds the ones read).
    pending_total: usize,
    /// When `pending_requests` was read: `expires_in_ms` counts down from here.
    pending_read_at: Instant,
    /// What the request card has been told by the person: checked options, which button has
    /// focus, whether the exact details are open. Reset when another request comes first.
    card_checked: std::collections::BTreeSet<usize>,
    card_focus: request_layout::Target,
    card_details: bool,
    /// How far the card body is scrolled, and whether its end has been in view (Allow needs it).
    card_scroll: f32,
    card_seen_end: bool,
    /// Core's refusal of the last typed answer, shown beside the field.
    card_error: Option<String>,
    /// `ui.toasts`: whether anything pops up.
    toast_mode: notices::Mode,
    /// Every notice, for the notification centre.
    notices: notices::Notices,
    /// The last key that went to a terminal: a card never takes keyboard focus while typing.
    last_typed_at: Option<Instant>,
    /// What the paste prompt shows about `pending_paste`.
    paste_summary: Option<paste_card::Summary>,
    paste_focus: request_layout::Target,
    event_seq: u64,
    selecting: Option<String>,
    mouse_drag: Option<(String, CoreMouseButton)>,
    pane_drag: Option<String>,
    /// The last sidebar row body that was clicked, to treat a double click as one toggle.
    last_row_click: Option<(Instant, String)>,
    /// The pane drag started from the pane's content (modifier drag), not its header.
    content_drag: bool,
    /// A link under the press that opens when the press turns out to be a click.
    pending_link: Option<String>,
    find: Option<FindState>,
    hover_link: Option<HoverLink>,
    link_probe: Option<(String, u16, u16)>,
    tab_drag: Option<TabDrag>,
    pane_drag_start: Option<Point>,
    pane_drag_moved: bool,
    resize_drag: Option<DividerDrag>,
    float_drag: Option<FloatDrag>,
    /// How many panes the shown tab holds (a zoomed tab shows one but still has them all).
    tab_pane_count: usize,
    sidebar_drag: Option<panel_ctl::SidebarDrag>,
    right_drag: Option<panel_ctl::RightDrag>,
    last_right_edge_click: Option<Instant>,
    /// The tab, pane or workspace whose name is being edited where it is shown.
    inline_rename: Option<accessibility::NavigationTarget>,
    /// The last click on a name that can be renamed, to tell a double click.
    last_name_click: Option<(Instant, accessibility::NavigationTarget)>,
    resize_preview: Option<(DividerAxis, f32)>,
    last_divider_click: Option<(String, Instant)>,
    hints: hints::Hints,
    /// When the sidebar edge was last pressed, for the double-click that resets its width.
    last_sidebar_edge_click: Option<Instant>,
    drop_preview: Option<(String, String)>,
    last_mouse_click: Option<(String, u16, u16, Instant, u8)>,
    /// A plain single click that may move the shell's text cursor when released in place.
    click_to_move: Option<(String, u16, u16)>,
    /// Files being dragged over the window, and where the last dropped one went.
    drops: dropfiles::DropState,
    /// The question the confirmation card asks.
    confirm: Option<confirm::Confirm>,
    /// The close/quit dialog, while it is open.
    quit: Option<quit::Dialog>,
    /// The inline close question of one pane, while it is open.
    strip: Option<pane_close::Strip>,
    /// The parameters of the last `worktree.remove` without force, to retry once it is confirmed.
    worktree_retry: Option<Value>,
    #[cfg(test)]
    fail_running_read: bool,
    /// The undo notice after a pane closed, and the one waiting for its close to finish.
    undo_toast: Option<pane_close::UndoToast>,
    pending_undo: Option<(pane_close::Toast, Instant)>,
    copy_sessions: Vec<String>,
    agents: Value,
    agents_pending: bool,
    agents_dirty: bool,
    agent_status: HashMap<String, (String, String, String)>,
    /// Handovers between agents, for the cards in the workspace corner.
    handovers: Value,
    appearance: Appearance,
    os_dark: bool,
    current_theme: Theme,
    /// `term.theme = shell`: sessions get no palette of ours (the chrome still needs colours).
    shell_palette: bool,
    themed_sessions: HashSet<String>,
    font_size: f32,
    font_family: String,
    /// The `ui.font` setting: the interface face list, or `system`.
    ui_font: String,
    /// The first title-bar tab a wheel scroll chose, with the tab that was active then.
    /// Where the title-bar tab strip is scrolled to, and the animation toward it.
    tab_strip: tabstrip::StripScroll,
    /// Wheel travel over the title-bar tabs not yet worth a whole tab.
    /// The first row the tab-overflow dropdown shows (the list scrolls by whole rows).
    overflow_first: usize,
    /// Saved hosts, what is connecting, and the Connections list position.
    conn: connections::State,
    /// Wheel travel over the overflow list not yet worth a whole row.
    overflow_wheel: f32,
    /// When the last tab switch started its rise-into-place (see `pane_transform`).
    tab_swap: Option<Instant>,
    /// Panes that just appeared in the tab shown, and when (`born`: scale in and fade in).
    born: Option<(Instant, Vec<String>)>,
    font_fallback: String,
    font_italic: bool,
    font_ligatures: bool,
    line_height: f32,
    cursor_style: CursorStyle,
    cursor_blink_setting: bool,
    last_cursor_blink: Instant,
    os_reduced_motion: bool,
    os_high_contrast: bool,
    cursor_visible: bool,
    window_focused: bool,
    /// The tab last reported to Core's alert policy (`alert.focus`): `Some(None)` is "looking at
    /// nothing", `None` is "never reported".
    alert_focus: Option<Option<String>>,
    window_occluded: bool,
    viewport_size: (u32, u32),
    initial_window_size: (u32, u32),
    snapshot_mode: bool,
    scale: f32,
    dismissed_approvals: HashSet<String>,
    pointer: (f64, f64),
    overlay: Overlay,
    attention_focused: bool,
    attention_query: String,
    focus_follows_pointer: bool,
    window_mode: bool,
    last_header_click: Option<(String, Instant)>,
    attention_shown_at: Option<Instant>,
    /// The approval the last frame drew in full (id), set by the draw path: Y answers only that.
    drawn_approval: std::cell::RefCell<Option<(String, Instant)>>,
    last_announcement: String,
    last_announcement_at: Instant,
    /// What `core.health` says is wrong (frozen stores, failing saves), shown on the banner line.
    health: health_banner::Watch,
    health_pending: bool,
    /// The layout could not be read, or the service is slow to start: shown on the banner line until a read works.
    layout_notice: Option<String>,
    /// The start-up layout bootstrap running on a thread (service-backed windows), until
    /// `setup_layout` takes its result.
    layout_boot: Option<layout_boot::Pending>,
    /// A newer release is available (set by the update check, shown on the banner line).
    update_notice: Option<String>,
    pending_announcement: Option<String>,
    /// What a request, an error or a paste prompt said: a slot terminal output cannot overwrite.
    priority_announcement: Option<(String, Instant)>,
    /// When the confirmation now showing fades; the window redraws once, then.
    fade_due: Option<Instant>,
    query: String,
    preedit: String,
    pending_action: Option<String>,
    workspace_name_selected: bool,
    clipboard_owner: Option<arboard::Clipboard>,
    workspace_name_caret: usize,
    /// The parameter form of the palette's chosen action, when one is open.
    form: Option<form::Form>,
    /// Show advanced: lists the advanced commands too. Off again when the palette closes.
    palette_advanced: bool,
    /// Names of the commands run from the palette, newest first.
    palette_recent: Vec<String>,
    /// The newest palette search, the one the worker still answers (older ones are skipped).
    palette_seq: u64,
    palette_latest: Arc<std::sync::atomic::AtomicU64>,
    palette_pending: bool,
    /// A command chosen whose parameters, presets or agents are being fetched off the UI thread.
    form_prep: Option<PendingForm>,
    /// Parameter names per action, asked of the service once (`param_cache.rs`).
    portable_keys: std::sync::Mutex<Option<std::collections::HashSet<String>>>,
    param_cache: std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>,
    /// What a paste into the palette reads in tests: no test touches the system clipboard.
    #[cfg(test)]
    fake_clipboard: Option<String>,
    prep_seq: u64,
    prep_tx: std::sync::mpsc::Sender<(u64, Value)>,
    prep_rx: std::sync::mpsc::Receiver<(u64, Value)>,
    /// The search results taken in so far (pages of `SEARCH_LIMIT`) and how many match in all.
    palette_raw: Vec<Value>,
    palette_matches: usize,
    palette_tx: std::sync::mpsc::Sender<(u64, usize, Value)>,
    palette_rx: std::sync::mpsc::Receiver<(u64, usize, Value)>,
    palette_dispatch: Option<dispatch::Dispatch>,
    /// Tests stand in for the service with this.
    palette_hook: Option<PaletteHook>,
    /// Live agents as of the last search, for the forms that pick one.
    palette_agents: Vec<Value>,
    /// Appearance and setting rows, built once per opening.
    palette_presets: Vec<Value>,
    palette_keep_advanced: bool,
    /// A folder chooser is open: no second one starts.
    chooser_open: bool,
    panels: panels::PanelsState,
    filtered: Vec<Value>,
    key_bindings: Vec<Value>,
    settings_sheet: Option<settings_sheet::SettingsSheet>,
    /// `ui.status_item`: whether the menu-bar icon is shown.
    #[cfg(target_os = "macos")]
    status_item: bool,
    /// Whether Core's Keep Mac Awake is on; `None` when it is not available.
    #[cfg(target_os = "macos")]
    keep_awake: Option<bool>,
    key_conflicts: Vec<Value>,
    user_bindings: Vec<Value>,
    pending_key_sequence: Option<(String, Instant)>,
    search_results: Vec<Value>,
    hint_results: Vec<Value>,
    selected: usize,
    /// Whether a context menu shows its lens: not until the pointer moves over it or a key is
    /// pressed (a menu opened from the keyboard shows it at once).
    menu_lens: bool,
    result: Option<(String, Instant)>,
    animations: bool,
    reduced_motion: bool,
    /// Panes still allowed to animate in the frame being composed (see `signal_motion`).
    signal_budget: std::cell::Cell<u8>,
    /// Whether the composed frame holds any motion, so the loop wakes only while it does.
    signal_animating: std::cell::Cell<bool>,
    clock_epoch: Instant,
    last_signal_frame: Instant,
    transition: Option<(Instant, HashMap<String, [f32; 4]>)>,
    popover_transition: Option<(Instant, bool)>,
    /// The focus ring: the tab it is in and where it is drawn, gliding to the focused card.
    focus_ring: Option<(String, motion::RectTween)>,
    /// The sidebar's selection lens, gliding between rows (`motion::MID`, spring).
    sidebar_lens: Option<motion::RectTween>,
    sidebar_lens_settled: bool,
    /// No clock-driven scene animation is waiting for its closing rebuild.
    scene_motion_settled: bool,
    /// A toast slide or fade ran in the last active frame: draw one more at rest.
    toast_was_animating: bool,
    /// When each pane started needing you (and whether its three pulses are done drawing).
    needs_since: std::cell::RefCell<HashMap<String, (Instant, bool)>>,
    /// The drawn rects of the sidebar and the right panel while their widths ease.
    left_panel_tween: Option<motion::RectTween>,
    /// The widths the side panels last had when fully open, to fade their content while they ease.
    panel_full: [f32; 2],
    /// The sidebar's last drawn mode (full list or rail) and when it last changed, for the
    /// content fade.
    sidebar_rail: Option<bool>,
    sidebar_mode_at: Option<Instant>,
    /// When the tabs last moved into the title bar, for the tray's entry.
    tray_at: Option<Instant>,
    /// The inbox row just cleared, where it was and when, for its slide-out.
    inbox_leaving: Option<(panels::InboxEntry, [f32; 4], Instant)>,
    /// Per pane: whether its header controls are showing and since when (their fade and slide).
    header_reveal: std::cell::RefCell<std::collections::HashMap<String, (bool, Instant)>>,
    /// The same per pane for the header's grab handle (the program tile turning into four arrows).
    handle_reveal: std::cell::RefCell<std::collections::HashMap<String, (bool, Instant)>>,
    /// Selection lenses (title-bar tab, segment, menu row) gliding to their rows.
    lens_glides: HashMap<(LensKind, usize), motion::RectTween>,
    /// Where the popover layer scales from, in device pixels.
    popover_origin: [f32; 2],
    right_panel_tween: Option<motion::RectTween>,
    /// The last frame drew the ring at rest; when not, one more frame is due once it settles.
    focus_ring_settled: bool,
    cell_transforms: Vec<[f32; 5]>,
    cell_offsets: Vec<Option<Point>>,
    underlay: UiScene,
    chrome: UiScene,
    cursor_transform: [f32; 5],
    param_fields: Vec<ParamField>,
    param_index: usize,
    param_values: serde_json::Map<String, Value>,
    last_layout: Value,
    /// A workspace switch under way: when it began and which way the tabs travel (+1 when the
    /// new workspace comes after the old one).
    ws_slide: Option<(Instant, f32)>,
    /// The tab capsules and sidebar rows as drawn last, kept to slide out on a switch.
    ws_ghost: [gpu::Fragment; 2],
    copy_mode: bool,
    pending_paste: Option<(String, String)>,
    bell_until: Option<Instant>,
    /// The focused button of the inbox entry that is selected.
    inbox_act: usize,
    /// The first inbox entry shown (the list scrolls by whole entries).
    inbox_first: usize,
    /// Set when the last pane or tab closed: the window closes, the service keeps running.
    close_window: bool,
    profiler: perf::FrameProfiler,
}

impl Drop for App {
    fn drop(&mut self) {
        // One shared wait for every worker (`dispatch::stop_all`).
        dispatch::stop_all([
            &mut self.input_dispatch,
            &mut self.tab_dispatch,
            &mut self.action_dispatch,
            &mut self.resize_dispatch,
            &mut self.palette_dispatch,
        ]);
    }
}

/// An action's result for the window: the reply, or `{"error": message}` after logging why.
fn reply_value(n: &str, result: backend::CallResult) -> Value {
    result.unwrap_or_else(|e| {
        eprintln!("seyal-term: action {n} failed: {}: {}", e.code, e.message);
        json!({"error":e.message})
    })
}

impl App {
    #[cfg(feature = "embedded")]
    fn with_runtime(proxy: Option<EventLoopProxy<UserEvent>>, rt: Arc<Runtime>) -> Self {
        Self::with_backend(proxy, Backend::Local(rt))
    }
    fn with_backend(proxy: Option<EventLoopProxy<UserEvent>>, rt: Backend) -> Self {
        let (palette_tx, palette_rx) = std::sync::mpsc::channel();
        let (prep_tx, prep_rx) = std::sync::mpsc::channel();
        let key_bindings = rt
            .call("keys.list", json!({}))
            .ok()
            .and_then(|v| v["bindings"].as_array().cloned())
            .unwrap_or_default();
        let input_dispatch = proxy
            .as_ref()
            .and_then(|_| Dispatch::start(rt.clone(), "terminal-input"));
        let resize_dispatch = proxy
            .as_ref()
            .and_then(|_| Dispatch::start(rt.clone(), "terminal-sizing"));
        Self {
            tile_context: Default::default(),
            proxy,
            input_dispatch,
            tab_dispatch: None,
            action_dispatch: None,
            resize_dispatch,
            resizes_pending: HashSet::new(),
            input_epoch: Default::default(),
            input_seen_epoch: 0,
            layout_serial: 0,
            layout_pending: false,
            layout_dirty: false,
            input_transition: InputTransition::default(),
            event_worker_running: Arc::new(AtomicBool::new(true)),
            window: None,
            gpu: None,
            accessibility: None,
            accessibility_ids: AccessibilityIds::default(),
            rt,
            #[cfg(feature = "embedded")]
            link: None,
            seen_restarts: 0,
            modifiers: ModifiersState::empty(),
            wheel_remainder: mouse::WheelRemainder::default(),
            cell: (1.0, 1.0),
            views: vec![],
            focused: String::new(),
            tab: String::new(),
            workspace: String::new(),
            screen: None,
            generation: vec![],
            pane_sizes: HashMap::new(),
            force_dirty: true,
            images: Vec::new(),
            images_pending: false,
            pending_requests: vec![],
            pending_total: 0,
            pending_read_at: Instant::now(),
            card_checked: Default::default(),
            card_focus: request_layout::Target::Deny,
            card_details: false,
            card_scroll: 0.0,
            card_seen_end: false,
            card_error: None,
            toast_mode: notices::Mode::Important,
            notices: Default::default(),
            last_typed_at: None,
            paste_summary: None,
            paste_focus: request_layout::Target::NotNow,
            event_seq: 0,
            selecting: None,
            mouse_drag: None,
            pane_drag: None,
            last_row_click: None,
            content_drag: false,
            pending_link: None,
            find: None,
            hover_link: None,
            link_probe: None,
            tab_drag: None,
            pane_drag_start: None,
            pane_drag_moved: false,
            resize_drag: None,
            float_drag: None,
            tab_pane_count: 0,
            sidebar_drag: None,
            right_drag: None,
            last_right_edge_click: None,
            inline_rename: None,
            last_name_click: None,
            resize_preview: None,
            last_divider_click: None,
            hints: hints::Hints::default(),
            last_sidebar_edge_click: None,
            drop_preview: None,
            last_mouse_click: None,
            click_to_move: None,
            drops: Default::default(),
            confirm: None,
            quit: None,
            strip: None,
            worktree_retry: None,
            #[cfg(test)]
            fail_running_read: false,
            undo_toast: None,
            pending_undo: None,
            copy_sessions: Vec::new(),
            agents: Value::Null,
            agents_pending: false,
            agents_dirty: false,
            agent_status: HashMap::new(),
            handovers: Value::Null,
            appearance: Appearance::default(),
            os_dark: true,
            current_theme: Theme::seyal_dark(),
            shell_palette: false,
            themed_sessions: HashSet::new(),
            font_size: 14.0,
            font_family: "monospace".into(),
            ui_font: "system".into(),
            tab_strip: tabstrip::StripScroll::default(),
            overflow_first: 0,
            conn: connections::State::default(),
            overflow_wheel: 0.0,
            tab_swap: None,
            born: None,
            font_fallback: String::new(),
            font_italic: false,
            font_ligatures: false,
            line_height: 1.0,
            cursor_style: CursorStyle::Block,
            cursor_blink_setting: true,
            last_cursor_blink: Instant::now(),
            os_reduced_motion: os_reduce_motion(),
            os_high_contrast: os_increase_contrast(),
            cursor_visible: true,
            window_focused: true,
            alert_focus: None,
            window_occluded: false,
            viewport_size: (1280, 800),
            initial_window_size: (900, 600),
            snapshot_mode: false,
            scale: 1.0,
            dismissed_approvals: HashSet::new(),
            pointer: (-1., -1.),
            overlay: Overlay::None,
            attention_focused: false,
            attention_query: String::new(),
            focus_follows_pointer: false,
            window_mode: false,
            last_header_click: None,
            attention_shown_at: None,
            drawn_approval: std::cell::RefCell::new(None),
            last_announcement: String::new(),
            last_announcement_at: Instant::now(),
            health: Default::default(),
            health_pending: false,
            layout_notice: None,
            layout_boot: None,
            update_notice: None,
            pending_announcement: None,
            priority_announcement: None,
            fade_due: None,
            query: String::new(),
            preedit: String::new(),
            pending_action: None,
            workspace_name_selected: false,
            clipboard_owner: None,
            workspace_name_caret: 0,
            form: None,
            palette_advanced: false,
            palette_recent: Vec::new(),
            palette_seq: 0,
            palette_latest: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            palette_pending: false,
            form_prep: None,
            param_cache: Default::default(),
            portable_keys: Default::default(),
            #[cfg(test)]
            fake_clipboard: None,
            prep_seq: 0,
            prep_tx,
            prep_rx,
            palette_raw: Vec::new(),
            palette_matches: 0,
            palette_tx,
            palette_rx,
            palette_dispatch: None,
            palette_hook: None,
            palette_agents: Vec::new(),
            palette_presets: Vec::new(),
            palette_keep_advanced: false,
            chooser_open: false,
            panels: panels::PanelsState::new(),
            filtered: vec![],
            key_bindings: vec![],
            settings_sheet: None,
            #[cfg(target_os = "macos")]
            status_item: true,
            #[cfg(target_os = "macos")]
            keep_awake: None,
            key_conflicts: vec![],
            user_bindings: key_bindings,
            pending_key_sequence: None,
            search_results: vec![],
            hint_results: vec![],
            selected: 0,
            menu_lens: false,
            result: None,
            animations: true,
            reduced_motion: false,
            signal_budget: std::cell::Cell::new(0),
            signal_animating: std::cell::Cell::new(false),
            clock_epoch: Instant::now(),
            last_signal_frame: Instant::now(),
            transition: None,
            focus_ring: None,
            focus_ring_settled: true,
            sidebar_lens: None,
            sidebar_lens_settled: true,
            scene_motion_settled: true,
            toast_was_animating: false,
            needs_since: std::cell::RefCell::new(HashMap::new()),
            left_panel_tween: None,
            panel_full: [0.0; 2],
            sidebar_rail: None,
            sidebar_mode_at: None,
            tray_at: None,
            inbox_leaving: None,
            header_reveal: Default::default(),
            handle_reveal: Default::default(),
            lens_glides: HashMap::new(),
            popover_origin: [0.0; 2],
            right_panel_tween: None,
            popover_transition: None,
            cell_transforms: Vec::new(),
            cell_offsets: Vec::new(),
            underlay: UiScene::default(),
            chrome: UiScene::default(),
            cursor_transform: [0.0, 0.0, 1.0, 1.0, 1.0],
            param_fields: Vec::new(),
            param_index: 0,
            param_values: serde_json::Map::new(),
            last_layout: Value::Null,
            ws_slide: None,
            ws_ghost: Default::default(),
            copy_mode: false,
            pending_paste: None,
            bell_until: None,
            inbox_act: 0,
            inbox_first: 0,
            close_window: false,
            profiler: perf::FrameProfiler::new(std::env::var_os("SEYAL_PERF").is_some()),
        }
    }
    fn launch_action(&mut self, name: String, params: Value) {
        if name == "tab.create" {
            self.create_tab(params);
            return;
        }
        if name == update::ACTION {
            self.start_update_check();
            return;
        }
        self.note_worktree_remove(&name, &params);
        let Some(proxy) = self.proxy.clone() else {
            self.call_in_place(&name, params);
            return;
        };
        let rt = self.rt.clone();
        let primary = !Backend::independent_action(&name);
        let change = match rt.begin_connection_change(&name) {
            Ok(change) => change,
            Err(error) => {
                self.toast(error.message);
                return;
            }
        };
        if self.action_dispatch.is_none() {
            self.action_dispatch = Dispatch::start(rt.clone(), "window-actions");
        }
        if !self.action_dispatch.as_ref().is_some_and(|queue| {
            queue.submit(move |worker| {
                let reply = if let Some(change) = change {
                    change.call(&name, params)
                } else if primary {
                    rt.call_on_window_connection(&name, params)
                } else {
                    worker.call(&name, params)
                };
                let result =
                    reply.unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}));
                let _ = proxy.send_event(UserEvent::ActionComplete(name, result));
            })
        }) {
            self.toast("Window action queue is full");
        }
    }
    fn call(&self, n: &str, p: Value) -> Value {
        reply_value(n, self.rt.call(n, p))
    }
    fn setup_layout(&mut self) {
        self.warm_param_cache();
        let result = self.take_bootstrap();
        self.apply_bootstrap(result);
        self.refresh_hosts();
    }
    fn apply_bootstrap(&mut self, result: layout_boot::Bootstrap) {
        match result {
            layout_boot::Bootstrap::Unreadable(reason) => {
                // Stays on the banner line (a toast would be gone in two seconds, before the
                // first frame) and names what to do.
                self.layout_notice = Some(format!(
                    "Could not read the layout ({reason}) · restart Seyal; if it persists, move layout.json aside in the state directory"
                ));
                return;
            }
            layout_boot::Bootstrap::Slow => {
                // The layout is unknown, not bad: no advice to discard it. The refresh below
                // reads whatever the service has by now, and a good read clears this.
                self.layout_notice =
                    Some("The Seyal service is slow to start · waiting for it".into());
            }
            layout_boot::Bootstrap::Ready { created } => {
                self.layout_notice = None;
                if let Some(workspace) = created {
                    self.workspace = workspace;
                }
            }
        }
        self.refresh_layout();
    }
    fn clear_layout(&mut self, layout: Value) {
        self.views.clear();
        self.focused.clear();
        self.tab.clear();
        self.workspace = layout["model"]["active_workspace"]
            .as_u64()
            .and_then(|i| layout["model"]["workspaces"].get(i as usize))
            .and_then(|workspace| workspace["id"].as_str())
            .unwrap_or_default()
            .to_owned();
        self.last_layout = layout;
        self.refresh_navigator();
        self.refresh_panels();
        self.transition = None;
        self.pane_sizes.clear();
        self.generation.clear();
        self.force_dirty = true;
    }
    fn refresh_layout(&mut self) {
        let layout = self.call("layout.get", json!({}));
        self.apply_layout(layout);
    }

    fn request_layout(&mut self) {
        if self.layout_pending || self.input_transition.pending {
            self.layout_dirty = true;
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            self.refresh_layout();
            return;
        };
        self.layout_pending = true;
        self.layout_dirty = false;
        let rt = self.rt.clone();
        let serial = self.layout_serial;
        std::thread::spawn(move || {
            let layout = rt.call_background("layout.get", json!({})).ok();
            let _ = proxy.send_event(UserEvent::LayoutReady(serial, layout));
        });
    }

    fn apply_layout(&mut self, l: Value) {
        self.layout_serial = self.layout_serial.wrapping_add(1);
        let old: HashMap<_, _> = self
            .views
            .iter()
            .map(|v| (v.pane.clone(), v.rect))
            .collect();
        let Some(workspaces) = l["model"]["workspaces"].as_array() else {
            return;
        };
        // A layout that reads clears the "could not read" and "slow service" notices.
        self.layout_notice = None;
        if workspaces.is_empty() {
            self.clear_layout(l);
            return;
        }
        let wi = l["model"]["active_workspace"].as_u64().unwrap_or(0) as usize;
        let Some(w) = workspaces.get(wi.min(workspaces.len() - 1)) else {
            return;
        };
        let Some(tabs) = w["tabs"].as_array() else {
            return;
        };
        if tabs.is_empty() {
            self.clear_layout(l);
            return;
        }
        let ti = w["active_tab"].as_u64().unwrap_or(0) as usize;
        let t = &tabs[ti.min(tabs.len() - 1)];
        let previous_workspace = std::mem::replace(
            &mut self.workspace,
            w["id"].as_str().unwrap_or("").to_owned(),
        );
        if !previous_workspace.is_empty() && previous_workspace != self.workspace {
            let old_index = workspaces
                .iter()
                .position(|ws| ws["id"] == previous_workspace.as_str());
            // Tabs travel the way the workspaces are ordered; a closed workspace slides left.
            let direction = old_index.map_or(1.0, |old| if old > wi { -1.0 } else { 1.0 });
            self.ws_slide = self.motion_allowed().then(|| (Instant::now(), direction));
        }
        let previous_tab =
            std::mem::replace(&mut self.tab, t["id"].as_str().unwrap_or("").to_owned());
        self.focused = t["focus"].as_str().unwrap_or("").to_owned();
        let mut vs = vec![];
        let floating = t["floating"]["pane"].as_str().map(str::to_owned);
        self.tab_pane_count = tree_pane_count(&t["root"]);
        if let Some(rs) = l["rects"][&self.tab].as_array() {
            for r in rs {
                let id = r["pane"].as_str().unwrap_or("");
                let a = &r["rect"];
                if let Some(p) = l["model"]["panes"]
                    .as_array()
                    .and_then(|panes| panes.iter().find(|p| p["id"] == id))
                {
                    vs.push(PaneView {
                        pane: id.to_owned(),
                        session: p["session"].as_str().unwrap_or("").to_owned(),
                        rect: [
                            a[0].as_f64().unwrap_or(0.) as f32,
                            a[1].as_f64().unwrap_or(0.) as f32,
                            a[2].as_f64().unwrap_or(1.) as f32,
                            a[3].as_f64().unwrap_or(1.) as f32,
                        ],
                        floating: floating.as_deref() == Some(id) && t["zoomed"].is_null(),
                    });
                }
            }
        }
        self.views = vs;
        self.last_layout = l;
        self.refresh_navigator();
        self.force_dirty = true;
        self.refresh_panels();
        // An entering tile has no previous bounds. Show the settled layout immediately
        // so it never overlaps a neighboring tile that is still shrinking.
        let same_panes = old.len() == self.views.len()
            && self.views.iter().all(|view| old.contains_key(&view.pane));
        if !same_panes {
            self.transition = None;
            // Switching to another tab: its cards rise into place (never under reduced motion).
            self.tab_swap =
                (!previous_tab.is_empty() && previous_tab != self.tab && self.motion_allowed())
                    .then(Instant::now);
            if self.tab_swap.is_some() {
                self.transition = self.tab_swap.map(|started| (started, HashMap::new()));
            } else if !previous_tab.is_empty()
                && previous_tab == self.tab
                && self.motion_allowed()
                && old
                    .keys()
                    .all(|id| self.views.iter().any(|v| v.pane == *id))
            {
                // Panes appeared in the tab being looked at: they grow in (the design's `born`).
                let now = Instant::now();
                let born: Vec<String> = self
                    .views
                    .iter()
                    .filter(|v| !old.contains_key(&v.pane))
                    .map(|v| v.pane.clone())
                    .collect();
                self.born = Some((now, born));
                self.transition = Some((now, HashMap::new()));
            }
        } else if self.motion_allowed()
            && self.resize_drag.is_none()
            && self.float_drag.is_none()
            && self
                .views
                .iter()
                .any(|v| old.get(&v.pane).is_some_and(|r| *r != v.rect))
        {
            self.transition = Some((Instant::now(), old));
        }
    }
    fn apply_events(&mut self, events: Value) {
        let Some(items) = events.as_array() else {
            return;
        };
        let mut layout_changed = false;
        for e in items {
            self.event_seq = self.event_seq.max(e["seq"].as_u64().unwrap_or(0));
            if e["kind"] == backend::GAP_KIND {
                // Events were missed (the window stalled, or the service dropped them): reload
                // everything events would have told it.
                self.settings();
                self.user_bindings = self.call("keys.list", json!({}))["bindings"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                self.refresh_agent_status();
                layout_changed = true;
            }
            if matches!(
                e["kind"].as_str(),
                Some("settings.changed" | "theme.preview" | "theme.reverted")
            ) {
                self.settings();
            }
            if e["kind"] == "config.reloaded" {
                self.config_note();
            }
            #[cfg(target_os = "macos")]
            self.apply_power_event(e);
            if e["kind"] == "keys.changed" {
                self.user_bindings = self.call("keys.list", json!({}))["bindings"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
            }
            if e["kind"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("host."))
            {
                self.refresh_hosts();
            }
            if e["kind"] == "alert.new" {
                self.on_alert(&e["data"]);
            }
            if e["kind"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("agent."))
            {
                self.refresh_agent_status();
            }
            if e["kind"] == "session.bell" {
                self.bell_until = Some(Instant::now() + Duration::from_millis(900));
                if let Some(window) = &self.window {
                    window.set_title("● Seyal Terminal");
                }
            }
            if e["kind"].as_str().is_some_and(|k| {
                k.starts_with("layout.")
                    || k.starts_with("pane.")
                    || k.starts_with("tab.")
                    || k.starts_with("workspace.")
            }) {
                layout_changed = true;
            }
        }
        if layout_changed {
            self.request_layout();
        }
    }
    fn active_session(&self) -> Option<&str> {
        self.views
            .iter()
            .find(|v| v.pane == self.focused)
            .map(|v| v.session.as_str())
    }
    /// The one place the pending requests or the dismissed set change. When a different request
    /// ends up first in line it starts its own half-second wait, and what was typed or selected
    /// for the old one (the highlighted option, the prompt text) is dropped: nothing meant for
    /// the old request can answer one that was never drawn. (Answering also needs
    /// `answer_enabled` at the key.)
    fn replace_pending(&mut self, change: impl FnOnce(&mut Self)) {
        let id_of = |app: &Self| {
            app.eligible_request()
                .map(|r| r["id"].as_str().unwrap_or("").to_owned())
        };
        let before = id_of(self);
        change(self);
        let after = id_of(self);
        if before != after {
            self.selected = 0;
            self.attention_query.clear();
            self.card_checked.clear();
            self.card_details = false;
            self.card_scroll = 0.0;
            self.card_seen_end = false;
            self.card_error = None;
            self.card_focus = self
                .eligible_request()
                .map_or(request_layout::Target::Deny, Self::default_card_focus);
        }
        self.attention_shown_at = shown_at_after_refresh(
            before.as_deref(),
            after.as_deref(),
            self.attention_shown_at,
            Instant::now(),
        );
    }
    /// Whether a frame has shown approval `id` in full for at least the half second.
    fn drawn_long_enough(&self, id: &str, now: Instant) -> bool {
        self.drawn_approval
            .borrow()
            .as_ref()
            .is_some_and(|(d, at)| {
                d == id
                    && now.saturating_duration_since(*at) >= std::time::Duration::from_millis(500)
            })
    }
    /// Removes an answered request from the list.
    fn drop_request(&mut self, id: &str) {
        self.replace_pending(|app| {
            let had = app.pending_requests.len();
            app.pending_requests.retain(|other| other["id"] != id);
            // The badge counts what waits in all: an answered request is one fewer until the
            // next read says otherwise.
            if app.pending_requests.len() < had {
                app.pending_total = app.pending_total.saturating_sub(1);
            }
            app.dismissed_approvals.remove(id);
        });
    }
    /// Reloads the pending requests from the runtime (`clear_dismissed`: also forgets which
    /// approvals were dismissed with Escape).
    fn reload_pending(&mut self, clear_dismissed: bool) {
        // Cleared before the refresh: paging looks past dismissed approvals.
        self.replace_pending(|app| {
            if clear_dismissed {
                app.dismissed_approvals.clear();
            }
            app.refresh_pending();
        });
    }
    fn eligible_request(&self) -> Option<&Value> {
        self.pending_requests.iter().find(|request| {
            !self
                .dismissed_approvals
                .contains(request["id"].as_str().unwrap_or(""))
        })
    }
    /// This window sizes the terminals it shows (one window at a time does), for a service.
    fn take_over_sizing(&mut self) {
        if !self.rt.is_remote() {
            return;
        }
        let client = self.rt.client_name();
        let sessions: Vec<_> = self.views.iter().map(|view| view.session.clone()).collect();
        let take_over = move |call: &mut dyn FnMut(&str, Value) -> backend::CallResult| {
            for session in sessions {
                let _ = call(
                    "session.resize_owner",
                    json!({"session":session,"client":client,"takeover":true}),
                );
            }
        };
        if let (Some(worker), Some(proxy)) = (&self.resize_dispatch, self.proxy.clone()) {
            if !worker.submit(move |worker| {
                take_over(&mut |method, params| worker.call(method, params));
                let _ = proxy.send_event(UserEvent::SizingTaken);
            }) {
                self.toast("Terminal resize queue is full");
            }
        } else if self.proxy.is_none() {
            take_over(&mut |method, params| self.rt.call(method, params));
        }
        self.pane_sizes.clear();
        self.force_dirty = true;
    }
    fn refresh_agent_status(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            let handovers = self.call("agent.handovers", json!({}));
            let agents = self.call("agent.list", json!({}));
            self.apply_agents(handovers, agents);
            return;
        };
        if self.agents_pending {
            self.agents_dirty = true;
            return;
        }
        self.agents_pending = true;
        let rt = self.rt.clone();
        std::thread::spawn(move || {
            let handovers = rt
                .call_background("agent.handovers", json!({}))
                .unwrap_or_default();
            let agents = rt
                .call_background("agent.list", json!({}))
                .unwrap_or_default();
            let _ = proxy.send_event(UserEvent::AgentsReady(handovers, agents));
        });
    }

    /// Tells Core which tab this window is showing (nothing while it is not in front), so its
    /// alert policy stays quiet about what the person is looking at and marks it seen. Called
    /// when it may have changed; one call only when it did.
    pub(super) fn report_attention_focus(&mut self) {
        let looking = (self.window_focused && !self.tab.is_empty()).then(|| self.tab.clone());
        if self.alert_focus.as_ref() == Some(&looking) {
            return;
        }
        self.alert_focus = Some(looking.clone());
        let mut params = json!({"client": format!("term-{}", std::process::id())});
        if let Some(tab) = looking {
            params["tab"] = json!(tab);
        }
        let _ = self.rt.call("alert.focus", params);
    }

    /// One alert from Core (`alert.new`): the one path agent news takes to a person. Core has
    /// already applied mute, sub-agent, focus and repeat rules and `notify.channel`; this window
    /// shows what is left. `in_app` raises a toast (`ui.toasts` decides which kinds show); with a
    /// service, the service sends system notifications, and only a window running its own
    /// runtime sends them here.
    fn on_alert(&mut self, alert: &Value) {
        match alert["channel"].as_str() {
            Some("in_app") => self.toast_alert(alert),
            // Only an embedded runtime sends system notifications from the window; a
            // service-only build always has the service send them.
            #[cfg(feature = "embedded")]
            Some("system") if !self.rt.is_remote() => {
                notify::show_alert(alert);
            }
            _ => {}
        }
    }

    /// A toast for an alert about an agent. An approval request has its own card.
    fn toast_alert(&mut self, alert: &Value) {
        let (Some(name), true) = (alert["agent"].as_str(), alert["request"].is_null()) else {
            return;
        };
        let news = match alert["kind"].as_str() {
            Some("request") => notices::News::Request,
            Some("failed") => notices::News::Failed,
            Some("done" | "turn") => notices::News::Finished,
            _ => return,
        };
        let agent = self.call("agent.get", json!({"agent": name}));
        let ws = agent["workspace"]
            .as_str()
            .and_then(|id| self.panels.workspace_names.get(id))
            .cloned()
            .unwrap_or_default();
        let reported = agent["reported_message"].as_str().filter(|m| !m.is_empty());
        let message = match news {
            notices::News::Request => reported
                .map(str::to_owned)
                .or_else(|| agent_ui::Wait::parse(&agent["wait"]).map(|w| w.headline()))
                .unwrap_or_else(|| "Waiting for you".to_owned()),
            notices::News::Failed => {
                reported.map_or_else(|| "Failed".to_owned(), |m| format!("Failed: {m}"))
            }
            notices::News::Finished if alert["kind"] == "turn" => "Finished its turn".to_owned(),
            notices::News::Finished => "Finished".to_owned(),
        };
        self.notices.push_attention(
            notices::Who {
                agent: name.to_owned(),
                // The tile its sidebar row shows (its pane's), else its kind.
                program: agent["pane"]
                    .as_str()
                    .and_then(|pane| self.panels.pane_tile(pane))
                    .or_else(|| agent["kind"].as_str())
                    .unwrap_or("")
                    .to_owned(),
                workspace: text_safe::clean(&ws),
                tab: text_safe::clean(agent["tab"]["name"].as_str().unwrap_or("")),
                news,
            },
            &text_safe::clean(&message),
            Instant::now(),
        );
        self.force_dirty = true;
    }

    /// Withdraws the toast of an agent that no longer waits.
    fn settle_waiting_toasts(&mut self, agents: &Value) {
        let waiting: Vec<String> = agents
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["state"] == "blocked")
            .filter_map(|a| a["agent"].as_str().map(str::to_owned))
            .collect();
        self.notices.settle_attention(&waiting);
    }

    fn apply_agents(&mut self, handovers: Value, agents: Value) {
        self.settle_waiting_toasts(&agents);
        self.agent_status.clear();
        self.panels.live.clear();
        self.panels.live_wait.clear();
        self.handovers = handovers;
        self.panels.act_agents = panels::act_agents(&agents);
        self.agents = agents;
        for agent in self.agents.as_array().into_iter().flatten() {
            if let Some(pane) = agent["pane"].as_str() {
                self.panels.live.insert(
                    pane.to_owned(),
                    agent["state"].as_str().unwrap_or("unknown").to_owned(),
                );
                if let Some(wait) = agent_ui::Wait::parse(&agent["wait"]) {
                    self.panels.live_wait.insert(pane.to_owned(), wait);
                }
                self.agent_status.insert(
                    pane.to_owned(),
                    (
                        agent["agent"].as_str().unwrap_or("agent").to_owned(),
                        agent["state"].as_str().unwrap_or("unknown").to_owned(),
                        agent["source"].as_str().unwrap_or("unknown").to_owned(),
                    ),
                );
            }
        }
    }
    fn action(&mut self, n: &str, p: Value) {
        match self.rt.call(n, p) {
            Ok(v) => {
                self.result = None;
                self.after_action(n, &v);
            }
            Err(e) => {
                // The window keeps running: the failure is logged and shown as a notice.
                eprintln!("seyal-term: action {n} failed: {}: {}", e.code, e.message);
                self.fail(&e.code, &e.message);
            }
        }
        self.refresh_layout();
        self.force_dirty = true;
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
    fn geometry(&self) -> Geometry {
        Geometry::new(self.viewport_size, self.scale, self.cell)
            .with_appearance(self.appearance)
            .with_window_inset(self.window_inset())
            .with_panels(self.panel_plan())
    }

    /// The grid's side margin: only where the system rounds the window, and not in full screen.
    fn window_inset(&self) -> f32 {
        let fullscreen = self
            .window
            .as_ref()
            .is_some_and(|w| w.fullscreen().is_some());
        if cfg!(target_os = "macos") && !fullscreen {
            self.appearance.metrics.window_inset
        } else {
            0.0
        }
    }

    fn activate_tab(&mut self, id: &str) {
        self.focus_tab(id.to_owned(), None);
        self.set_overlay(Overlay::None);
    }

    fn new_tab(&mut self) {
        let mut params = json!({"workspace":self.workspace});
        if self.snapshot_mode {
            params["argv"] = json!(["/bin/sh", "-i"]);
        }
        self.create_tab(params);
    }

    /// The pane popped out of the tiling in the shown tab, if any.
    fn floating_pane(&self) -> Option<&str> {
        self.views
            .iter()
            .find(|view| view.floating)
            .map(|view| view.pane.as_str())
    }

    /// Whether a pane's header offers Pop Out: only when the tab holds another pane. `Some`
    /// carries whether the pane floats now (the control then reads Pop In).
    fn pop_out_state(&self, pane: &str) -> Option<bool> {
        (self.tab_pane_count >= 2).then(|| self.floating_pane() == Some(pane))
    }

    fn zoomed(&self, pane: &str) -> bool {
        active_workspace_tabs(&self.last_layout)
            .iter()
            .any(|tab| tab["zoomed"] == pane)
    }

    fn toggle_zoom(&mut self) {
        self.action("pane.zoom_toggle", json!({"pane":self.focused}));
        self.sync();
    }
}

fn display_cwd(path: &str) -> String {
    tabstrip::tilde_path(path)
}

/// Where a pane's terminal text sits, in physical pixels of the window.
struct PaneArea {
    origin: [f32; 2],
    size: [f32; 2],
    cell: (f32, f32),
}

/// A pane's screen as the window sees it: the latest the runtime or service has sent.
struct ScreenSnap {
    screen: Arc<Screen>,
    generation: u64,
}

/// A window's two-way link with its service: it reports focus and the pane shown, and serves
/// `ui.screenshot` on a private socket the service forwards to.
#[cfg(feature = "embedded")]
struct WindowLink {
    reporter: windows::Reporter,
    last: windows::WindowState,
    _bridge: SnapshotSocket,
}

fn active_workspace(layout: &Value) -> Option<&Value> {
    let model = &layout["model"];
    let active = model["active_workspace"].as_u64().unwrap_or(0) as usize;
    model["workspaces"].as_array()?.get(active)
}

fn active_workspace_tabs(layout: &Value) -> &[Value] {
    active_workspace(layout)
        .and_then(|workspace| workspace["tabs"].as_array())
        .map_or(&[], Vec::as_slice)
}
