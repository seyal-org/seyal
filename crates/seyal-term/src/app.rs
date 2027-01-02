#[path = "app/a11y_text.rs"]
mod a11y_text;
#[path = "app/accessibility.rs"]
mod accessibility;
#[cfg(test)]
#[path = "app/accessibility_tests.rs"]
mod accessibility_tests;
#[path = "agent_form.rs"]
mod agent_form;
#[path = "app/agent_pager.rs"]
mod agent_pager;
#[path = "app/agent_reports.rs"]
mod agent_reports;
#[path = "agent_ui.rs"]
mod agent_ui;
#[path = "appearance.rs"]
mod appearance;
#[path = "approval.rs"]
mod approval;
#[path = "app/away.rs"]
mod away;
#[path = "backend.rs"]
mod backend;
#[cfg(feature = "embedded")]
#[path = "bench.rs"]
mod bench;
#[path = "chrome.rs"]
mod chrome;
#[path = "app/clipboard_flow.rs"]
mod clipboard_flow;
#[path = "app/command_place.rs"]
mod command_place;
#[path = "app/command_results.rs"]
mod command_results;
#[path = "app/command_results_a11y.rs"]
mod command_results_a11y;
#[path = "app/command_results_draw.rs"]
mod command_results_draw;
#[path = "app/command_results_sync.rs"]
mod command_results_sync;
#[cfg(test)]
#[path = "app/command_results_tests.rs"]
mod command_results_tests;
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
#[path = "app/compose_motion.rs"]
mod compose_motion;
#[cfg(test)]
#[path = "app/compose_tests.rs"]
mod compose_tests;
#[path = "confirm.rs"]
mod confirm;
#[path = "app/confirm_flow.rs"]
mod confirm_flow;
#[path = "confirm_generic.rs"]
mod confirm_generic;
#[path = "cx/mod.rs"]
mod cx;
#[path = "damage.rs"]
mod damage;
#[cfg(feature = "embedded")]
#[path = "diagnostics.rs"]
mod diagnostics;
mod dispatch;
#[cfg(target_os = "macos")]
#[path = "notify/dock.rs"]
mod dock;
#[path = "dragpos.rs"]
mod dragpos;
#[path = "dropfiles.rs"]
mod dropfiles;
#[path = "app/editor_keys.rs"]
mod editor_keys;
#[path = "app/events.rs"]
mod events;
#[path = "failed_marks.rs"]
mod failed_marks;
#[path = "app/failed_task.rs"]
mod failed_task;
#[path = "app/field_accessibility.rs"]
mod field_accessibility;
#[path = "app/field_editor.rs"]
mod field_editor;
#[path = "app/first_steps.rs"]
mod first_steps;
#[path = "app/folder_picker.rs"]
mod folder_picker;
#[path = "form.rs"]
mod form;
#[path = "form_build.rs"]
mod form_build;
#[cfg(test)]
#[path = "app/form_edit_tests.rs"]
mod form_edit_tests;
#[path = "app/form_pointer.rs"]
mod form_pointer;
#[path = "app/give_agent.rs"]
mod give_agent;
#[path = "gpu.rs"]
mod gpu;
#[path = "health_banner.rs"]
mod health_banner;
#[path = "app/hints.rs"]
mod hints;
#[path = "app/hover_card.rs"]
mod hover_card;
#[path = "icon_metrics.rs"]
mod icon_metrics;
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
#[path = "layout_picker.rs"]
mod layout_picker;
#[path = "app/layout_picker_modal.rs"]
mod layout_picker_modal;
#[path = "links.rs"]
mod links;
#[path = "macos_menu.rs"]
mod macos_menu;
#[cfg(test)]
#[path = "app/motion_idle_tests.rs"]
mod motion_idle_tests;
#[path = "app/output_doc.rs"]
mod output_doc;
#[cfg(test)]
#[path = "app/output_doc_tests.rs"]
mod output_doc_tests;
#[path = "app/output_view.rs"]
mod output_view;
#[path = "app/output_view_draw.rs"]
mod output_view_draw;
#[cfg(test)]
#[path = "app/output_view_tests.rs"]
mod output_view_tests;
#[path = "app/paste_flow.rs"]
mod paste_flow;
#[path = "text_edit.rs"]
mod text_edit;
#[cfg(test)]
#[path = "app/title_words_tests.rs"]
mod title_words_tests;
#[path = "app/waiting.rs"]
mod waiting;
#[path = "app/waiting_a11y.rs"]
mod waiting_a11y;
#[path = "app/waiting_draw.rs"]
mod waiting_draw;
#[cfg(test)]
#[path = "app/waiting_tests.rs"]
mod waiting_tests;
// Platform-neutral on purpose: another platform's menu bar can render the same model. Only the
// macOS renderer (`macos_menu.rs`) uses it today.
#[cfg(test)]
#[path = "app/cancel_audit_tests.rs"]
mod cancel_audit_tests;
#[path = "connections.rs"]
mod connections;
#[path = "connections_activity.rs"]
mod connections_activity;
#[path = "connections_agents.rs"]
mod connections_agents;
#[path = "connections_forwards.rs"]
mod connections_forwards;
#[path = "connections_keys.rs"]
mod connections_keys;
#[path = "connections_kube.rs"]
mod connections_kube;
#[path = "connections_pods.rs"]
mod connections_pods;
#[cfg(test)]
#[path = "app/decision_keys_tests.rs"]
mod decision_keys_tests;
#[path = "environment_tag.rs"]
mod environment_tag;
#[cfg(test)]
#[path = "app/field_text_tests.rs"]
mod field_text_tests;
#[cfg(test)]
#[path = "app/handoff_ui_tests.rs"]
mod handoff_ui_tests;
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
#[cfg(test)]
#[path = "app/modal_wheel_tests.rs"]
mod modal_wheel_tests;
#[path = "motion.rs"]
mod motion;
#[path = "app/mouse.rs"]
mod mouse;
#[cfg(test)]
#[path = "app/mouse_tests.rs"]
mod mouse_tests;
#[path = "app/move_drop.rs"]
mod move_drop;
#[path = "app/move_flow.rs"]
mod move_flow;
#[path = "move_pick.rs"]
mod move_pick;
#[path = "move_pick_draw.rs"]
mod move_pick_draw;
#[cfg(test)]
#[path = "app/notice_flow_tests.rs"]
mod notice_flow_tests;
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
#[path = "palette_here.rs"]
mod palette_here;
#[path = "app/palette_input.rs"]
mod palette_input;
#[path = "app/palette_pick.rs"]
mod palette_pick;
#[cfg(test)]
#[path = "app/palette_pick_tests.rs"]
mod palette_pick_tests;
#[path = "palette_rows.rs"]
mod palette_rows;
#[path = "pane_close.rs"]
mod pane_close;
#[path = "app/pane_close_flow.rs"]
mod pane_close_flow;
#[cfg(test)]
#[path = "app/pane_close_tests.rs"]
mod pane_close_tests;
#[cfg(test)]
#[path = "app/pane_menu_tests.rs"]
mod pane_menu_tests;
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
#[path = "pick.rs"]
mod pick;
#[path = "place.rs"]
mod place;
#[path = "place_menu.rs"]
mod place_menu;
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
#[path = "app/restore_flow.rs"]
mod restore_flow;
#[path = "restore_notice.rs"]
mod restore_notice;
#[cfg(test)]
#[path = "app/restore_notice_tests.rs"]
mod restore_notice_tests;
#[path = "restore_offer.rs"]
mod restore_offer;
mod review_flow;
#[path = "row_actions.rs"]
mod row_actions;
#[path = "app/row_actions_flow.rs"]
mod row_actions_flow;
#[cfg(test)]
#[path = "app/row_actions_tests.rs"]
mod row_actions_tests;
#[path = "app/rules.rs"]
mod rules;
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
#[cfg(test)]
#[path = "app/titlebar_jump_tests.rs"]
mod titlebar_jump_tests;
#[path = "tokens.rs"]
mod tokens;
#[path = "transfer.rs"]
mod transfer;
#[cfg(test)]
#[path = "transfer_tests.rs"]
mod transfer_tests;
#[cfg(test)]
#[path = "app/ui_tests.rs"]
mod ui_tests;
#[path = "app/ui_zoom.rs"]
mod ui_zoom;
#[path = "update.rs"]
mod update;
#[path = "wake.rs"]
mod wake;
#[cfg(all(test, feature = "embedded"))]
#[path = "app/window_slow_tests.rs"]
mod window_slow_tests;
#[cfg(feature = "embedded")]
#[path = "windows.rs"]
mod windows;
#[path = "workspaces.rs"]
mod workspaces;
#[path = "app/worktree_flow.rs"]
mod worktree_flow;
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
#[cfg(test)]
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
    FrameAnimation, GpuPainter, ImageDraw, LensKind, Motion, POPOVER_TRAVEL, UiScene, WindowGpu,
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
    /// Quick Connect (`cx`).
    QuickConnect,
    ChooseLayout,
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
    /// A step of an upload or download running on its worker.
    Transfer(transfer::Step),
    /// A palette search finished on its worker.
    PaletteReady,
    /// The finished-commands list of a pane arrived on its worker.
    CommandsReady,
    /// The waiting messages of an agent arrived on their worker.
    WaitingReady,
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
    PanelChanges(u64, String, Value),
    /// An answer to a review call made off the UI thread.
    Review(review_flow::Reply),
    /// The failed-task card of a run, read off the window thread.
    FailedCard(String, Vec<(String, String)>, failed_task::FailedRead),
    PanelState(Value),
    /// Bounded run detail, timeline, and maintenance work returned by the service worker.
    RunIo(panel_ctl::RunIoReply),
    /// One stable-cursor page of run history, fetched from the service worker.
    ActivityRuns(panel_ctl::ActivityRunsReply),
    /// A folder's project marker was looked up off the UI thread (`None`: no marker).
    TileContext(String, Option<String>),
    Health(Option<Value>),
    /// Desktop appearance from a probe that ran off the UI thread.
    OsAppearance(Option<bool>),
    /// `session.list`, read with the health poll, for the restored strips.
    Continuity(u64, Option<Value>),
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
    /// The window's own reads, apart from the actions a person starts.
    read_dispatch: Option<Dispatch>,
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
    /// `last_typed_at` as it was before the key now being handled.
    typed_before: Option<Instant>,
    /// When the question now up appeared, if it did so by itself.
    confirm_arrived: Option<Instant>,
    /// The lit row of Sessions or the inbox (`rules`).
    lit_list: rules::Watched,
    /// What the paste prompt shows about `pending_paste`.
    paste_summary: Option<paste_card::Summary>,
    /// Buttons, chosen command and dropdown of finished commands (`command_results`).
    commands: command_results::State,
    /// Messages waiting for agents (`waiting`).
    waiting: waiting::State,
    paste_focus: request_layout::Target,
    event_seq: u64,
    selecting: Option<String>,
    /// The pane whose selection the pointer is making, from press to release, whatever the unit
    /// (cell, word or line): on release Core copies it when `term.copy_on_release` is on.
    selection_to_finish: Option<String>,
    composer_pointer: panel_ctl::review::composer::ComposerPointer,
    composer_drafts: Vec<panels::review_composer::Composer>,
    /// The message of a cancelled Send, per checkout.
    send_messages: Vec<(String, String)>,
    /// A draft that made way while another comment is rewritten.
    composer_aside: Option<panels::review_composer::Composer>,
    mouse_drag: Option<(String, CoreMouseButton)>,
    pane_drag: Option<String>,
    /// The last sidebar row body that was clicked, to treat a double click as one toggle.
    last_row_click: Option<(Instant, String)>,
    /// The pane drag started from the pane's content (modifier drag), not its header.
    content_drag: bool,
    /// A link under the press handled when the press turns out to be a click.
    pending_link: Option<links::Click>,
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
    /// Tests set this to make a read behave as a busy/failed read, to check that a refresh
    /// keeps the theme, font, keybindings, hosts and approval inbox instead of wiping them.
    #[cfg(test)]
    fail_reads: bool,
    #[cfg(test)]
    read_fault: Option<(&'static str, &'static str)>,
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
    /// Operating-system appearance. A Light or Dark pin does not change this.
    os_dark: bool,
    /// A desktop appearance probe is running off the UI thread.
    os_probe_pending: bool,
    /// When the last desktop appearance probe finished.
    last_os_probe: Option<Instant>,
    /// The native window theme last applied: `None` follows the system.
    native_theme_applied: Option<Option<winit::window::Theme>>,
    current_theme: Theme,
    /// `term.theme = shell`: sessions get no palette of ours (the chrome still needs colours).
    shell_palette: bool,
    themed_sessions: HashSet<String>,
    theme_sync: theme_sync::ThemeSync,
    font_size: f32,
    /// The font size at which the interface has its normal size (`ui.zoom_base_font`).
    zoom_base: f32,
    font_family: String,
    /// The `ui.font` setting: the interface face list, or `system`.
    ui_font: String,
    /// The first title-bar tab a wheel scroll chose, with the tab that was active then.
    /// Where the title-bar tab strip is scrolled to, and the animation toward it.
    tab_strip: tabstrip::StripScroll,
    /// Pages that are tabs of this window, not of Core's layout (`window_tabs`).
    window_tabs: window_tabs::WindowTabs,
    /// The pane the person chose in the sidebar while a window tab is in front.
    picked_pane: Option<String>,
    /// Counts what the person does in a page tab; an earlier answer must not outlive it.
    page_touch: u64,
    /// Actions launched that may open a pane, with `page_touch` at the launch.
    pending_opens: Vec<(String, u64)>,
    /// Wheel travel over the title-bar tabs not yet worth a whole tab.
    /// The first row the tab-overflow dropdown shows (the list scrolls by whole rows).
    overflow_first: usize,
    /// Saved hosts, what is connecting, and the Connections list position.
    conn: connections::State,
    /// Quick Connect, the Connections view and the pane hooks.
    cx: cx::State,
    /// The scope pills of the palette and Quick Connect.
    scopes: cx::scopes::Active,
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
    alert_focus: Option<((u64, u64), Option<String>)>,
    #[cfg(test)]
    focus_reports: u32,
    window_occluded: bool,
    viewport_size: (u32, u32),
    initial_window_size: (u32, u32),
    snapshot_mode: bool,
    /// Points to pixels: the window system's scale times the text zoom (`ui_zoom.rs`).
    scale: f32,
    /// The window system's own scale, before the text zoom.
    device_scale: f32,
    dismissed_approvals: HashSet<String>,
    pointer: (f64, f64),
    overlay: Overlay,
    layout_picker: layout_picker::State,
    layout_picker_keys: layout_picker_modal::HeldKeys,
    attention_focused: bool,
    attention_query: String,
    attention_edit: text_edit::TextEditState,
    focus_follows_pointer: bool,
    option_as_alt: bool,
    #[cfg(target_os = "macos")]
    option_as_alt_retry: Option<Instant>,
    window_mode: bool,
    last_header_click: Option<(String, Instant)>,
    /// The tab grid last reported to Core's placement guard.
    reported_grid: (String, u16, u16),
    /// The pane the last needs-you jump went for, and the pane in front when it did: a jump
    /// that could not show its agent goes on to the next one the next time.
    jump_attempt: Option<(String, String)>,
    attention_shown_at: Option<Instant>,
    /// The approval the last frame drew in full (id), set by the draw path: Y answers only that.
    drawn_approval: std::cell::RefCell<Option<(String, Instant)>>,
    last_announcement: String,
    last_announcement_at: Instant,
    /// What `core.health` says is wrong (frozen stores, failing saves), shown on the banner line.
    health: health_banner::Watch,
    health_pending: bool,
    /// Strips for panes whose original process ended (#147), from `session.list` continuity.
    restore_notices: restore_notice::Notices,
    /// The programs offered for resuming and the card now shown; asked once per window.
    restore_offer: Option<(restore_offer::Offer, usize)>,
    restore_offered: bool,
    /// The first-open panel of a new profile (B6.1).
    first_steps: first_steps::State,
    /// Task text the next hand-over form opens with (a failed task given to another agent).
    handover_fill: Option<String>,
    away: away::State,
    /// The one question about agent reports (A2.4).
    agent_reports: agent_reports::State,
    /// An unexpected service restart, dismissible after its banner was presented.
    service_interruption: Option<restore_flow::InterruptionNotice>,
    scene_interruption: Option<String>,
    /// The layout could not be read, or the service is slow to start: shown on the banner line until a read works.
    layout_notice: Option<String>,
    /// The start-up layout bootstrap running on a thread (service-backed windows), until
    /// `setup_layout` takes its result.
    layout_boot: Option<layout_boot::Pending>,
    /// A newer release is available (set by the update check, shown on the banner line).
    update_notice: Option<String>,
    /// A problem in the config file or the theme, shown on the status line for as long as it is
    /// there. It is a state, not an event: a reload that finds the same problem changes nothing.
    config_notice: Option<String>,
    /// This window runs without the shared service (it could not own the socket).
    service_notice: Option<String>,
    /// Action id to catalogue title, filled once off the UI thread (see `failure_title`).
    action_titles: commands::TitleCache,
    /// The theme's own problem, kept apart so a config read does not clear it.
    theme_notice: Option<String>,
    pending_announcement: Option<String>,
    /// What a request, an error or a paste prompt said: a slot terminal output cannot overwrite.
    priority_announcement: Option<(String, Instant)>,
    /// When the confirmation now showing fades; the window redraws once, then.
    fade_due: Option<Instant>,
    query: String,
    query_edit: text_edit::TextEditState,
    preedit: String,
    pending_action: Option<String>,
    /// The parameter form of the palette's chosen action, when one is open.
    form: Option<form::Form>,
    /// The palette choosing one thing in place (see `pick.rs`), instead of a form.
    pick: Option<pick::Pick>,
    /// The command list as it was when a command was chosen, for going back from a pick.
    list_before: pick::Saved,
    /// Tab chose the command: it opens only if it is a pick, otherwise nothing changes.
    probing: bool,
    /// Names of the commands run from the palette, newest first.
    palette_recent: Vec<String>,
    /// The newest palette search, the one the worker still answers (older ones are skipped).
    palette_seq: u64,
    palette_latest: Arc<std::sync::atomic::AtomicU64>,
    palette_pending: bool,
    /// A command chosen whose parameters, presets or agents are being fetched off the UI thread.
    form_prep: Option<PendingForm>,
    /// The New Agent Task text kept when the form closed without starting, for next time.
    agent_task_draft: String,
    /// New Agent Task forms that were started, oldest first, each kept until Core answers so a
    /// failure reopens it with everything as it was. Window actions run one at a time in order,
    /// so each `agent.start` answer belongs to the oldest one waiting.
    agent_task_started: std::collections::VecDeque<form::Form>,
    /// Parameter names per action, asked of the service once (`param_cache.rs`).
    portable_keys: std::sync::Mutex<Option<std::collections::HashSet<String>>>,
    param_cache: std::sync::Mutex<std::collections::HashMap<String, Vec<param_cache::Param>>>,
    /// What a paste into the palette reads in tests: no test touches the system clipboard.
    #[cfg(test)]
    fake_clipboard: Option<String>,
    form_pointer: form_pointer::FormPointer,
    prep_seq: u64,
    prep_tx: std::sync::mpsc::Sender<(u64, Value)>,
    prep_rx: std::sync::mpsc::Receiver<(u64, Value)>,
    /// The search results taken in so far (pages of `SEARCH_LIMIT`) and how many match in all.
    palette_raw: Vec<Value>,
    palette_matches: usize,
    palette_tx: std::sync::mpsc::Sender<(u64, usize, Value)>,
    palette_rx: std::sync::mpsc::Receiver<(u64, usize, Value)>,
    palette_dispatch: Option<dispatch::Dispatch>,
    /// Search Panes uses the same bounded Core projection on a worker so typing never blocks
    /// terminal input. Sequence and overlay checks discard replies for an older query or view.
    pane_search_seq: u64,
    pane_search_latest: Arc<std::sync::atomic::AtomicU64>,
    pane_search_pending: bool,
    pane_search_tx: std::sync::mpsc::Sender<(u64, String, Value)>,
    pane_search_rx: std::sync::mpsc::Receiver<(u64, String, Value)>,
    pane_search_dispatch: Option<dispatch::Dispatch>,
    /// Tests stand in for the service with this.
    palette_hook: Option<PaletteHook>,
    /// Live agents as of the last search, for the forms that pick one.
    palette_agents: Vec<Value>,
    /// Appearance and setting rows, built once per opening.
    palette_presets: Vec<Value>,
    /// `palette.favorites` as of the last search: keys listed first when nothing is typed.
    palette_favorites: Vec<String>,
    /// `palette.favorite_key`: the chord that toggles the selected row as a favorite.
    palette_favorite_key: String,
    /// `palette.actions_key`, with the platform's own when none is set: the chord that opens the
    /// actions menu of the highlighted row.
    palette_actions_key: String,
    /// The action a row menu item is about to run and the menu's words for it: a card that asks
    /// first calls it by the same name the person chose.
    row_item_words: Option<(String, String)>,
    /// The row to select again when the next search arrives (after a favorite toggle).
    palette_reselect: Option<String>,
    /// A folder chooser is open: no second one starts.
    chooser_open: bool,
    panels: panels::PanelsState,
    filtered: Vec<Value>,
    key_bindings: Vec<Value>,
    settings_sheet: Option<settings_sheet::SettingsSheet>,
    /// Settings stepped aside for a confirmation of a command with a home there: the page to come
    /// back to once it is answered, with the result.
    settings_return: Option<settings_sheet::SettingsReturn>,
    /// `ui.status_item`: whether the menu-bar icon is shown.
    #[cfg(target_os = "macos")]
    status_item: bool,
    /// Whether Core's Keep Mac Awake is on; `None` when it is not available.
    #[cfg(target_os = "macos")]
    keep_awake: Option<bool>,
    key_conflicts: Vec<Value>,
    /// Key bindings the saved bindings file or the config file asked for and did not get
    /// (`keys.conflicts` `problems`).
    key_problems: Vec<Value>,
    user_bindings: Vec<Value>,
    /// What did not answer and is read again (`app/reread.rs`).
    reread: reread::Reread,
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
    /// Dropped files waiting on the upload card, and the transfer running (CONN-013).
    pending_upload: Option<transfer::PendingUpload>,
    transfer: Option<transfer::Live>,
    transfer_dispatch: Option<Dispatch>,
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
            &mut self.read_dispatch,
            &mut self.resize_dispatch,
            &mut self.palette_dispatch,
            &mut self.pane_search_dispatch,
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

#[path = "app/agent_events.rs"]
mod agent_events;
#[path = "app/commands.rs"]
mod app_commands;
#[path = "app/requests.rs"]
mod app_requests;
#[path = "app/bound.rs"]
mod bound;
#[cfg(test)]
#[path = "app/bound_tests.rs"]
mod bound_tests;
#[path = "app/initialization.rs"]
mod initialization;
#[path = "app/layout_state.rs"]
mod layout_state;
#[path = "app/reread.rs"]
mod reread;
#[cfg(test)]
#[path = "app/reread_tests.rs"]
mod reread_tests;
#[path = "app/theme_sync.rs"]
mod theme_sync;
#[cfg(test)]
#[path = "app/theme_sync_tests.rs"]
mod theme_sync_tests;
#[path = "app/window_review.rs"]
mod window_review;
#[cfg(test)]
#[path = "app/window_tab_tests.rs"]
mod window_tab_tests;
#[path = "app/window_tabs.rs"]
mod window_tabs;
#[path = "app/workspace_state.rs"]
mod workspace_state;

impl App {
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
                self.internal("resize_queue_full", "terminal resize queue is full");
            }
        } else if self.proxy.is_none() {
            take_over(&mut |method, params| self.rt.call(method, params));
        }
        self.pane_sizes.clear();
        self.force_dirty = true;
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
