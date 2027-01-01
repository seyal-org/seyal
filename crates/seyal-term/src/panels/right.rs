//! The right panel: one card with a full-width Changes / Files / Activity segment, a close button
//! and a hairline, then the list of the segment shown. This file is the pure part (where things
//! sit, what a click means, what the Activity rows say) and the drawing; the window's state changes
//! live in `panel_ctl.rs`.
//!
//! Everything shown comes from untrusted places (file names, diffs, an agent's own message), so
//! every string is made printable and bounded before it is stored (see [`plain`]), and the diff
//! shows hunks and lines only.

use super::*;
use crate::app::gpu::{UiShape, UiText};
use crate::app::menu_glyphs::{self, Glyph};
use crate::app::process_tile::TileKind;
use crate::app::{kit, tokens};

#[path = "agent_changes.rs"]
pub(super) mod agent_changes;
use agent_changes::draw_agent_changes;
#[path = "right/changes_draw.rs"]
mod changes_draw;
#[path = "right/review_draw.rs"]
mod review_draw;
#[path = "right/run_evidence.rs"]
mod run_evidence;

/// A list row in Changes and Files (the design's file row).
pub(crate) const LIST_ROW: f32 = 30.0;
/// A diff line: 11.5 pt text at 1.55 leading.
pub(crate) const DIFF_LINE: f32 = 18.0;
/// An Activity row: tile, name and chip over a subtitle.
pub(crate) const ACT_ROW: f32 = 48.0;
/// The header: padding 8, the 28 pt segment, padding 8.
const HEAD: f32 = 44.0;
const PAD: f32 = 8.0;
const CLOSE: f32 = 26.0;
/// The "Back to Activity" row above a run's detail views.
const BACK_HEIGHT: f32 = 24.0;
/// The segment row that switches between a run's views, and the gap under it.
const SEG_ROW: f32 = 28.0;
const SEG_GAP: f32 = 6.0;
const RUN_SEGMENT_COUNT: usize = 5;
const SEG_HEIGHT: f32 = 28.0;
const SEG_PAD: f32 = 2.0;
const CARD_RADIUS: f32 = 14.0;
const DIFF_RADIUS: f32 = 10.0;
/// The diff box's path row.
pub(crate) const DIFF_HEAD: f32 = 28.0;
const FILE_TILE: f32 = crate::app::icon_metrics::TILE_FILE;
const ACT_TILE: f32 = crate::app::icon_metrics::TILE_COMPACT;
/// The segment labels, in order.
const SEGMENTS: [(&str, RightMode); 3] = [
    ("Changes", RightMode::Changes),
    ("Files", RightMode::Files),
    ("Activity", RightMode::Activity),
];

// ------------------------------------------------------------------ layout

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct RightLayout {
    pub mode: RightMode,
    /// The segment's tray.
    pub seg: Rect,
    /// The three segment items, equal widths inside the tray.
    pub tabs: [(Rect, RightMode); 3],
    pub close: Rect,
    /// The hairline under the header.
    pub rule: Rect,
    /// The list's header (folder or repository); empty in Activity, whose rows carry captions.
    pub title: Rect,
    /// Where the rows of the list go (changed files, directory entries, Activity rows).
    pub list: Rect,
    /// Where the diff of the selected file goes (empty outside Changes).
    pub body: Rect,
    /// The "Back to Activity" row of a run's detail views (empty elsewhere).
    pub back: Rect,
    /// A run's header: agent name and state pill, and the line of facts (empty elsewhere).
    pub run_head: Rect,
    /// The row that switches between a run's views (empty outside a run's views).
    pub segments: Rect,
    /// The Summary's "Needs you" card (empty when nothing needs the person).
    pub card: Rect,
    /// Notes between the header and the list: what the view could not load, and the Summary's sentence.
    pub context: Rect,
    /// The review footer strip; empty unless there are comments.
    pub footer: Rect,
    /// All changes | New since I sent; empty until something was sent.
    pub since: Rect,
    /// The part of `body` above its rows.
    pub head: f32,
    /// Where the card's content ends.
    pub list_bottom: f32,
}

impl RightLayout {
    pub(crate) fn list_rows(&self) -> usize {
        (self.list[3] / LIST_ROW).floor().max(0.0) as usize
    }

    pub(crate) fn diff_rows(&self) -> usize {
        ((self.body[3] - self.head - 8.0) / DIFF_LINE)
            .floor()
            .max(0.0) as usize
    }
}

/// The layout of the card `rect` for `mode`; `wanted` is how many changed files the list has.
pub(in crate::app) fn right_layout(rect: Rect, mode: RightMode, wanted: usize) -> RightLayout {
    let [x, y, w, h] = rect;
    let close = [x + w - PAD - CLOSE, y + (HEAD - CLOSE) * 0.5, CLOSE, CLOSE];
    let seg = [
        x + 10.0,
        y + PAD,
        (close[0] - 6.0 - (x + 10.0)).max(0.0),
        SEG_HEIGHT,
    ];
    let item_w = ((seg[2] - 2.0 * SEG_PAD) / 3.0).max(0.0);
    let tabs = std::array::from_fn(|i| {
        (
            [
                seg[0] + SEG_PAD + i as f32 * item_w,
                seg[1] + SEG_PAD,
                item_w,
                SEG_HEIGHT - 2.0 * SEG_PAD,
            ],
            SEGMENTS[i].1,
        )
    });
    let rule = [x, y + HEAD, w, 1.0];
    let top = y + HEAD + 1.0;
    let inner = (w - 2.0 * PAD).max(0.0);
    let bottom = y + h - PAD;
    let empty = |at: f32| [x + PAD, at, inner, 0.0];
    if mode == RightMode::Activity {
        return RightLayout {
            mode,
            seg,
            tabs,
            close,
            rule,
            title: empty(top),
            list: [x + PAD, top + PAD, inner, (bottom - top - PAD).max(0.0)],
            body: empty(bottom),
            back: empty(top),
            run_head: empty(top),
            segments: empty(top),
            card: empty(top),
            context: empty(top),
            footer: empty(bottom),
            since: [0.0; 4],
            head: DIFF_HEAD,
            list_bottom: bottom,
        };
    }
    let title = [x + PAD, top + 4.0, inner, kit::GROUP_HEIGHT];
    let area_top = title[1] + title[3];
    let area_h = (bottom - area_top).max(0.0);
    let (list_h, body) = match mode {
        RightMode::Changes if wanted > 0 => {
            let most = ((area_h * 0.42) / LIST_ROW).floor().max(2.0);
            let list_h = ((wanted as f32).min(most) * LIST_ROW).min(area_h);
            let at = area_top + list_h + 6.0;
            (
                list_h,
                [
                    x + PAD + 2.0,
                    at,
                    (inner - 4.0).max(0.0),
                    (bottom - at).max(0.0),
                ],
            )
        }
        _ => (area_h, empty(bottom)),
    };
    RightLayout {
        mode,
        seg,
        tabs,
        close,
        rule,
        title,
        list: [x + PAD, area_top, inner, list_h],
        body,
        back: empty(top),
        run_head: empty(top),
        segments: empty(top),
        card: empty(top),
        context: empty(top),
        footer: empty(bottom),
        since: [0.0; 4],
        head: DIFF_HEAD,
        list_bottom: bottom,
    }
}

/// The right panel layout after applying state-owned Run Detail geometry. Run Detail uses the
/// Activity surface even when the user's underlying panel mode is Changes.
pub(in crate::app) fn panel_layout(rect: Rect, state: &PanelsState) -> RightLayout {
    let mut layout = right_layout(rect, state.content_mode(), state.list_len());
    if let Some(run) = state.run_evidence.as_ref() {
        match layout.mode {
            RightMode::Activity => {
                let width = layout.list[2];
                let heights = run_evidence::run_heights(run, (width - 16.0).max(0.0));
                let bottom = layout.list[1] + layout.list[3];
                let [x, _, w, _] = layout.list;
                let mut y = layout.list[1] - PAD;
                layout.back = [x, y, w, BACK_HEIGHT];
                y += BACK_HEIGHT;
                layout.run_head = [x, y, w, heights.head];
                y += heights.head;
                layout.segments = [x, y, w, SEG_ROW];
                y += SEG_ROW + SEG_GAP;
                layout.title = [x, y, w, heights.title];
                y += heights.title;
                layout.card = [x, y, w, (heights.card - SEG_GAP).max(0.0)];
                y += heights.card;
                layout.context = [x, y, w, heights.context];
                y += heights.context;
                layout.footer = [x, bottom - heights.footer, w, heights.footer];
                layout.list = [x, y, w, (bottom - heights.footer - y).max(0.0)];
            }
            // The run's Git changes use the two-column geometry: push it down by the back row.
            RightMode::Changes => {
                layout.back = [
                    layout.title[0],
                    layout.title[1],
                    layout.title[2],
                    BACK_HEIGHT,
                ];
                layout.segments = [
                    layout.title[0],
                    layout.title[1] + BACK_HEIGHT,
                    layout.title[2],
                    SEG_ROW,
                ];
                let shift = BACK_HEIGHT + SEG_ROW + SEG_GAP;
                layout.title[1] += shift;
                layout.list[1] += shift;
                layout.body[1] += shift;
                if layout.body[3] > 0.0 {
                    layout.body[3] = (layout.body[3] - shift).max(0.0);
                } else {
                    layout.list[3] = (layout.list[3] - shift).max(0.0);
                }
            }
            RightMode::Files => {}
        }
    }
    super::changes_split::arrange(&mut layout, state);
    super::review::reserve(&mut layout, rect, state);
    layout
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum RightHit {
    Tab(RightMode),
    Close,
    /// The "Back to Activity" row of a run's detail views.
    Back,
    /// Row `n` of the visible list (not yet offset by scrolling): Changes and Files.
    Row(usize),
    /// Segment `n` of a run's view switch (see `run_segments`).
    RunSegment(usize),
    /// The Summary's "Needs you" card.
    NeedsCard,
    /// Somewhere in the Activity list (rows differ in height; see [`act_hit`]).
    Activity,
    Body,
}

pub(in crate::app) fn right_hit(
    layout: &RightLayout,
    point: Point,
    run_detail: bool,
) -> Option<RightHit> {
    if let Some((_, mode)) = layout.tabs.iter().find(|(r, _)| contains(*r, point)) {
        return Some(RightHit::Tab(*mode));
    }
    if contains(layout.close, point) {
        return Some(RightHit::Close);
    }
    if contains(layout.back, point) {
        return Some(RightHit::Back);
    }
    if run_detail && contains(layout.segments, point) {
        let at = (point[0] - layout.segments[0]) / layout.segments[2].max(1.0);
        return Some(RightHit::RunSegment(
            ((at * RUN_SEGMENT_COUNT as f32) as usize).min(RUN_SEGMENT_COUNT - 1),
        ));
    }
    if run_detail && contains(layout.card, point) {
        return Some(RightHit::NeedsCard);
    }
    if contains(layout.list, point) {
        if run_detail {
            return Some(RightHit::Row(
                ((point[1] - layout.list[1]) / LIST_ROW) as usize,
            ));
        }
        if layout.mode == RightMode::Activity {
            return Some(RightHit::Activity);
        }
        let row = ((point[1] - layout.list[1]) / LIST_ROW) as usize;
        return Some(RightHit::Row(row));
    }
    contains(layout.body, point).then_some(RightHit::Body)
}

// ---------------------------------------------------------------- activity

/// How an Activity chip reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ChipTone {
    /// Needs the person (an approval or a question).
    Need,
    /// A background job or process that runs (the design's green `Running`).
    Run,
    /// An agent turn in progress: the colour of the `Working` status everywhere else.
    Work,
    Bad,
}

/// One Activity row: an agent or a background job.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ActRow {
    pub key: Option<String>,
    pub run_id: Option<String>,
    pub name: String,
    /// The program the tile stands for.
    pub tile: Option<String>,
    pub chip: Option<(String, ChipTone)>,
    /// How long ago, shown instead of a chip.
    pub age: Option<String>,
    pub sub: String,
    pub place: Option<Place>,
}

/// The processes and jobs in Activity, using the same agent names as the sidebar. The owner
/// agent (or, without one, the pane) leads the subtitle so a row says whose it is first.
fn act_background(state: &PanelsState) -> impl Iterator<Item = ActRow> + '_ {
    let labels: std::collections::HashMap<_, _> = state
        .activity
        .agents
        .iter()
        .map(|agent| agent.name.as_str())
        .zip(state.agent_labels())
        .collect();
    state.activity.background.iter().map(move |job| {
        let owner = job
            .owner
            .as_ref()
            .map(|name| labels.get(name.as_str()).unwrap_or(name).clone());
        let label = if job.label.trim().is_empty() {
            "Background task".to_owned()
        } else {
            job.label.clone()
        };
        // A job that has just started has no age to show yet.
        let age = (job.secs >= 5).then(|| super::bell::age_text(job.secs));
        // Who runs it comes first, then where (workspace, tab and pane), then for how long.
        let trail = job
            .place
            .as_ref()
            .map(|place| state.place_trail(place))
            .filter(|trail| !trail.is_empty());
        ActRow {
            key: job.id.as_ref().map(|id| format!("background:{id}")),
            run_id: None,
            tile: Some(job.program.clone())
                .filter(|p| !p.is_empty())
                .or_else(|| label.split_whitespace().next().map(str::to_owned)),
            name: label,
            chip: Some(("Running".into(), ChipTone::Run)),
            age: None,
            sub: Some(
                [owner, trail, age]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
            )
            .filter(|parts| !parts.is_empty())
            .map_or_else(|| "Just started".to_owned(), |parts| parts.join(" \u{b7} ")),
            place: job.place.clone(),
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ActItem {
    Caption(&'static str),
    /// Row `n` of the selectable rows (background work first, then agent runs).
    Row(usize),
}

/// The Activity list top to bottom: a caption, then its rows, for each group that has rows.
/// Agents are not listed here: the sidebar shows them.
pub(in crate::app) fn act_items(background: usize, runs: usize) -> Vec<ActItem> {
    let mut items = Vec::new();
    if background > 0 {
        items.push(ActItem::Caption("Processes & jobs"));
        items.extend((0..background).map(ActItem::Row));
    }
    if runs > 0 {
        items.push(ActItem::Caption("Agent runs · E exports"));
        items.extend((background..background + runs).map(ActItem::Row));
    }
    items
}

fn act_height(item: ActItem) -> f32 {
    match item {
        ActItem::Caption(_) => kit::CAPTION_HEIGHT,
        ActItem::Row(_) => ACT_ROW,
    }
}

/// The items shown from `first` in `height` points: whole items only, with their offsets.
pub(in crate::app) fn act_window(
    items: &[ActItem],
    first: usize,
    height: f32,
) -> Vec<(usize, f32, ActItem)> {
    let mut out = Vec::new();
    let mut y = 0.0;
    for (index, item) in items.iter().enumerate().skip(first) {
        let h = act_height(*item);
        if y + h > height + 0.01 {
            break;
        }
        out.push((index, y, *item));
        y += h;
    }
    out
}

/// `first`, moved only as far as needed for the item of row `selected` to show in `height`.
pub(in crate::app) fn act_keep_visible(
    items: &[ActItem],
    first: usize,
    selected: usize,
    height: f32,
) -> usize {
    let Some(at) = items
        .iter()
        .position(|item| *item == ActItem::Row(selected))
    else {
        return first.min(items.len().saturating_sub(1));
    };
    // The caption above the first row of a group comes with it.
    let top = if at > 0 && matches!(items[at - 1], ActItem::Caption(_)) {
        at - 1
    } else {
        at
    };
    let mut first = first.min(top.max(first).min(items.len().saturating_sub(1)));
    if top < first {
        return top;
    }
    while first < at
        && !act_window(items, first, height)
            .iter()
            .any(|(i, ..)| *i == at)
    {
        first += 1;
    }
    first
}

/// The selectable row under `point`, when it is one.
pub(in crate::app) fn act_hit(
    items: &[ActItem],
    first: usize,
    list: Rect,
    point: Point,
) -> Option<usize> {
    act_window(items, first, list[3])
        .into_iter()
        .find_map(|(_, y, item)| match item {
            ActItem::Row(n) if contains([list[0], list[1] + y, list[2], ACT_ROW], point) => Some(n),
            _ => None,
        })
}

impl PanelsState {
    /// The Activity rows as the panel lists them: background work, then agent runs.
    pub(crate) fn act_rows(&self) -> Vec<ActRow> {
        let mut rows: Vec<ActRow> = act_background(self).collect();
        rows.extend(self.activity.runs.iter().enumerate().map(|(index, run)| {
            ActRow {
                key: None,
                run_id: Some(run.run_id.clone()),
                name: format!(
                    "{}{} · {}",
                    "  ".repeat(run.depth),
                    run.agent,
                    super::activity::disposition_label(&run.disposition, run.state)
                ),
                tile: Some("agent".into()),
                chip: if run.needs_attention {
                    Some(("Needs attention".to_owned(), ChipTone::Need))
                } else if run.state == super::activity::RunState::Unknown
                    // A finished run already says so after its name.
                    || (run.state == super::activity::RunState::Completed
                        && run.disposition != "live")
                {
                    None
                } else {
                    let tone = if run.state == super::activity::RunState::Failed {
                        ChipTone::Bad
                    } else {
                        ChipTone::Work
                    };
                    Some((run.state.label().to_owned(), tone))
                },
                age: None,
                sub: [
                    (!run.activity.is_empty()).then(|| run.activity.clone()),
                    run.parent_run_id.as_ref().map(|id| {
                        let shown = id.chars().take(12).collect::<String>();
                        if self.activity.runs.iter().any(|candidate| {
                            &candidate.run_id == id && candidate.root_run_id == run.root_run_id
                        }) {
                            format!("child of {shown}")
                        } else if self
                            .activity
                            .runs
                            .iter()
                            .any(|candidate| &candidate.run_id == id)
                        {
                            format!("parent in another root {shown}")
                        } else {
                            format!("parent not loaded {shown}")
                        }
                    }),
                    Some(run.source.clone()),
                    run.pinned.then(|| "Pinned".into()),
                    (index == 0)
                        .then(|| self.activity.runs_notice.clone())
                        .flatten(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
                place: None,
            }
        }));
        if self.activity.runs.is_empty()
            && let Some(notice) = &self.activity.runs_notice
        {
            rows.push(ActRow {
                key: None,
                run_id: None,
                name: "Run history unavailable".into(),
                tile: Some("command".into()),
                chip: None,
                age: None,
                sub: notice.clone(),
                place: None,
            });
        }
        if self.activity.runs_loading || self.activity.runs_more {
            rows.push(ActRow {
                key: Some("activity:more-runs".into()),
                run_id: None,
                name: if self.activity.runs_loading {
                    "Loading more runs…".into()
                } else {
                    "More run history".into()
                },
                tile: Some("agent".into()),
                chip: None,
                age: None,
                sub: if self.activity.runs_loading {
                    "Please wait".into()
                } else {
                    "Load the next stable page".into()
                },
                place: None,
            });
        }
        rows
    }

    fn act_run_row_count(&self) -> usize {
        self.activity.runs.len()
            + usize::from(self.activity.runs.is_empty() && self.activity.runs_notice.is_some())
            + usize::from(self.activity.runs_loading || self.activity.runs_more)
    }

    pub(crate) fn act_row_count(&self) -> usize {
        self.activity.background.len() + self.act_run_row_count()
    }

    pub(crate) fn act_item_count(&self) -> usize {
        let background = self.activity.background.len();
        let runs = self.act_run_row_count();
        background + runs + usize::from(background > 0) + usize::from(runs > 0)
    }

    pub(crate) fn act_items(&self) -> Vec<ActItem> {
        act_items(self.activity.background.len(), self.act_run_row_count())
    }
}

// ----------------------------------------------------------------- drawing

fn text(scene: &mut UiScene, rect: Rect, text: &str, size: f32, color: UiColor, style: TextStyle) {
    if rect[2] > 0.0 && rect[3] > 0.0 && !text.is_empty() {
        scene.text(UiText {
            rect,
            text: text.to_owned(),
            color,
            size,
            medium: style.medium,
            weight: style.semibold,
            align_right: style.right,
            align_center: style.center,
            ellipsize_middle: style.middle,
            ellipsize_start: style.start,
            mono: style.mono,
            ..UiText::default()
        });
    }
}

#[derive(Clone, Copy, Default)]
struct TextStyle {
    medium: bool,
    semibold: bool,
    right: bool,
    middle: bool,
    start: bool,
    /// The terminal's font (code and diff lines).
    mono: bool,
    center: bool,
}

fn t2(colors: ChromeColors) -> UiColor {
    tokens::text_secondary(colors.dark)
}

fn t3(colors: ChromeColors) -> UiColor {
    tokens::text_tertiary(colors.dark)
}

/// The base and the leaf of `path`: `("src/app", "main.rs")`.
pub(in crate::app) fn split_path(path: &str) -> (&str, &str) {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((dir, leaf)) => (dir, leaf),
        None => ("", path),
    }
}

/// The wash behind a hovered or selected row.
fn row_wash(scene: &mut UiScene, rect: Rect, colors: ChromeColors) {
    scene.shape(UiShape {
        rect,
        fill: tokens::hover(colors.dark),
        border_width: Some(0.0),
        radii: [8.0; 4],
        ..UiShape::default()
    });
}

pub(in crate::app) fn draw_right(
    scene: &mut UiScene,
    rect: Rect,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        return;
    }
    scene.shape(UiShape {
        rect,
        fill: colors.surface,
        // No accent outline around the whole panel: keyboard focus shows on the row.
        border: colors.border,
        border_width: Some(colors.metrics.border * 0.5),
        radii: [CARD_RADIUS; 4],
        shadows: tokens::elevation(tokens::Elevation::Card, colors.dark),
        ..UiShape::default()
    });
    let layout = panel_layout(rect, state);
    let selected = SEGMENTS
        .iter()
        .position(|(_, mode)| *mode == state.segment_mode())
        .unwrap_or(0);
    kit::segmented(
        scene,
        layout.seg,
        &SEGMENTS.map(|(label, _)| label),
        selected,
        kit::SegSize::Standard,
        colors,
    );
    let close = layout.close;
    if contains(close, pointer) {
        scene.shape(UiShape {
            rect: close,
            fill: tokens::hover(colors.dark),
            border_width: Some(0.0),
            radii: [8.0; 4],
            ..UiShape::default()
        });
    }
    super::super::chrome::icon(
        scene,
        [close[0] + close[2] * 0.5, close[1] + close[3] * 0.5],
        super::super::chrome::Icon::Close,
        t3(colors),
    );
    scene.shape(UiShape {
        rect: layout.rule,
        fill: tokens::line(colors.dark),
        border_width: Some(0.0),
        ..UiShape::default()
    });
    if let Some(run) = state.run_evidence.as_ref() {
        draw_back(scene, &layout, pointer, colors);
        run_evidence::draw_segments(scene, &layout, run, pointer, colors);
    }
    if let Some(run) = state.run_evidence.as_ref()
        && (run.view != RunView::Changes || !run.git_loaded)
    {
        run_evidence::draw(scene, &layout, state, run, pointer, colors);
        return;
    }
    review_draw::footer(scene, &layout, state, pointer, colors);
    if let Some(sheet) = state.review.sheet.as_ref().filter(|_| state.review_here()) {
        // Drawn last, above the list or the diff.
        let bottom = if layout.footer[3] > 0.0 {
            layout.footer[1] - 6.0
        } else {
            rect[1] + rect[3] - 8.0
        };
        let parts = super::review::sheet::parts(
            sheet,
            rect[0] + 6.0,
            rect[2] - 12.0,
            super::review::sheet::At::Above(bottom),
            (rect[1] + 4.0, rect[1] + rect[3] - 4.0),
        );
        draw_changes(scene, &layout, state, pointer, colors);
        scene.start_overlay();
        super::review::sheet::draw(scene, sheet, &parts, &state.review.preedit, pointer, colors);
        return;
    }
    match state.content_mode() {
        RightMode::Changes => draw_changes(scene, &layout, state, pointer, colors),
        RightMode::Files => draw_files(scene, &layout, state, pointer, colors),
        RightMode::Activity => draw_activity(scene, &layout, state, pointer, colors),
    }
}

/// The row that leaves a run's detail views for the Activity list (Esc does the same).
fn draw_back(scene: &mut UiScene, layout: &RightLayout, pointer: Point, colors: ChromeColors) {
    let at = layout.back;
    if at[2] <= 0.0 || at[3] <= 0.0 {
        return;
    }
    if contains(at, pointer) {
        scene.shape(UiShape {
            rect: at,
            fill: tokens::hover(colors.dark),
            border_width: Some(0.0),
            radii: [8.0; 4],
            ..UiShape::default()
        });
    }
    text(
        scene,
        [at[0] + 8.0, at[1] + 4.0, (at[2] - 16.0).max(0.0), 16.0],
        "\u{2039} Back to Activity",
        11.5,
        t2(colors),
        TextStyle {
            medium: true,
            ..TextStyle::default()
        },
    );
    let hint_w = kit::text_width("Esc", 10.5) + 4.0;
    text(
        scene,
        [at[0] + at[2] - 8.0 - hint_w, at[1] + 5.0, hint_w, 14.0],
        "Esc",
        10.5,
        t3(colors),
        TextStyle {
            right: true,
            ..TextStyle::default()
        },
    );
}

/// An empty state across the list area.
fn empty(
    scene: &mut UiScene,
    layout: &RightLayout,
    title: &str,
    detail: &str,
    colors: ChromeColors,
) {
    let area = [
        layout.title[0],
        layout.title[1],
        layout.title[2],
        (layout.list[1] + layout.list[3] - layout.title[1]).max(0.0),
    ];
    kit::empty_state(
        scene,
        area,
        TileKind::Process(None),
        title,
        detail,
        None,
        colors,
    );
}

/// One file-like row: a tile, the name and the directory right-aligned in tertiary text.
#[allow(clippy::too_many_arguments)]
fn file_row(
    scene: &mut UiScene,
    rect: Rect,
    tile: TileKind<'_>,
    name: &str,
    dir: &str,
    bold: bool,
    lit: bool,
    colors: ChromeColors,
) {
    if lit {
        row_wash(scene, rect, colors);
    }
    let [x, y, w, h] = rect;
    // A plain folder or file is a line glyph; only a changed file keeps its lettered tile.
    let plain = match tile {
        TileKind::Action("folder") => Some(Glyph::Folder),
        TileKind::Action("logs") => Some(Glyph::Lines),
        _ => None,
    };
    if let Some(glyph) = plain {
        menu_glyphs::draw(
            scene,
            [x + 8.0 + FILE_TILE * 0.5, y + h * 0.5],
            glyph,
            colors.text,
        );
    } else {
        kit::glyph_tile(
            scene,
            [x + 8.0, y + (h - FILE_TILE) * 0.5],
            FILE_TILE,
            tile,
            None,
            colors.surface,
            colors,
        );
    }
    let dir_w = if dir.is_empty() {
        0.0
    } else {
        kit::text_width(dir, 11.0).min(w * 0.4)
    };
    let left = x + 8.0 + FILE_TILE + 9.0;
    let name_w = (x + w - 8.0 - left - if dir_w > 0.0 { dir_w + 9.0 } else { 0.0 }).max(0.0);
    text(
        scene,
        [left, y, name_w, h],
        name,
        12.5,
        colors.text,
        TextStyle {
            medium: bold,
            middle: true,
            ..TextStyle::default()
        },
    );
    text(
        scene,
        [x + w - 8.0 - dir_w, y, dir_w, h],
        dir,
        11.0,
        t3(colors),
        TextStyle {
            right: true,
            start: true,
            ..TextStyle::default()
        },
    );
}

fn draw_changes(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    if let Some(view) = &state.agent_changes {
        draw_agent_changes(scene, layout, state, view, pointer, colors);
        return;
    }
    if let Some(run) = state.run_evidence.as_ref()
        && (run.view != RunView::Changes || !run.git_loaded)
    {
        run_evidence::draw(scene, layout, state, run, pointer, colors);
        return;
    }
    let changes = &state.changes;
    let since = review_draw::since(scene, layout, state, colors);
    if let Some(error) = &changes.error {
        empty(scene, layout, "Changes unavailable", error, colors);
        return;
    }
    if changes.repo.is_empty() {
        empty(
            scene,
            layout,
            "No repository",
            "The focused pane is not in a git repository.",
            colors,
        );
        return;
    }
    if state.split_changes() {
        if state.shown_file().is_none() {
            changes_draw::list(scene, layout, state, pointer, colors);
            review_draw::list(scene, layout, state, pointer, colors);
        } else if !review_draw::list(scene, layout, state, pointer, colors) {
            changes_draw::head(scene, layout, state, pointer, colors);
            changes_draw::diff(scene, layout, state, pointer, colors);
        }
        return;
    }
    let run_note = state.run_evidence.as_ref().map(|run| {
        let stale = if run.stale && run.git_loaded {
            " · stale snapshot"
        } else {
            ""
        };
        let earlier = run
            .earlier_changes
            .as_deref()
            .map_or("", |what| match what {
                "untracked" => " · earlier untracked changes included",
                "excluded" => " · earlier excluded changes included",
                _ => "",
            });
        let id = run.run_id.chars().take(12).collect::<String>();
        let timeline = run.timeline.last().map_or_else(
            || "no timeline events".to_owned(),
            |event| format!("latest: {}", plain(event, 96)),
        );
        let worktree = if run.worktrees == 0 {
            "no linked Git worktree".to_owned()
        } else if run.worktrees > 1 {
            format!(
                "worktree {}/{} · ←/→ to switch",
                run.worktree + 1,
                run.worktrees
            )
        } else {
            format!("worktree {}", run.worktree + 1)
        };
        let lineage = run.parent_run_id.as_ref().map_or_else(
            || format!("root {}", run.root_run_id.chars().take(8).collect::<String>()),
            |parent| format!("child of {}", parent.chars().take(8).collect::<String>()),
        );
        let task = run.tasks.first().map_or_else(String::new, |task| {
            let word = if task.state_word.is_empty() {
                &task.status
            } else {
                &task.state_word
            };
            format!(" · task {} {}", task.id, word)
        });
        let attention = run.attention.as_ref().map_or_else(String::new, |a| format!(" · needs attention: {a}"));
        let wait = if run.wait.is_empty() { String::new() } else { format!(" · waiting: {}", plain(&run.wait, 48)) };
        let pinned = if run.pinned { " · pinned" } else { "" };
        format!("Run {id} · {worktree} · {lineage} · {} {} {} · R refresh · T timeline · writer not verified · {timeline}{task}{attention}{wait}{stale}{earlier}{pinned}",
            run.link_kind, run.run_state, run.source)
    });
    let branch = run_note
        .as_deref()
        .or_else(|| state.focused_row().and_then(|r| r.branch.as_deref()));
    kit::section_header(
        scene,
        [
            layout.title[0] - 4.0,
            layout.title[1],
            layout.title[2] + 8.0 - since,
            layout.title[3],
        ],
        &folder_name(&changes.repo),
        Some(changes.files.len()),
        branch.filter(|_| since == 0.0),
        kit::HeaderStyle::Group,
        colors,
    );
    if changes.files.is_empty() {
        if review_draw::list(scene, layout, state, pointer, colors) {
            return;
        }
        let (title, detail) = if state.loading.is_some() {
            ("Reading changes", "Looking at the repository.")
        } else if state.review.show_since {
            (
                "Nothing changed since you sent",
                "Choose All changes to see every change.",
            )
        } else {
            ("No changes", "Everything here matches the last commit.")
        };
        empty(scene, layout, title, detail, colors);
        return;
    }
    // A comment mode has its own ring; the file list gives up its one.
    let keyed =
        state.focus == Some(PanelFocus::Right) && state.keyboard_focus && !state.review_moded();
    let visible = layout.list_rows();
    let shown = changes.files.len().saturating_sub(state.first).min(visible);
    let mut ring = None;
    for (n, file) in changes
        .files
        .iter()
        .enumerate()
        .skip(state.first)
        .take(visible)
    {
        let r = [
            layout.list[0],
            layout.list[1] + (n - state.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let (dir, leaf) = split_path(&file.path);
        file_row(
            scene,
            r,
            TileKind::FileStatus(file.status),
            leaf,
            dir,
            n == state.selected,
            n == state.selected || contains(r, pointer),
            colors,
        );
        if keyed && n == state.selected {
            ring = Some(r);
        }
    }
    if let Some(r) = ring {
        kit::row_focus_ring(scene, r, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        state.first,
        shown,
        changes.files.len(),
        colors.surface,
        colors,
    );
    if !review_draw::list(scene, layout, state, pointer, colors) {
        changes_draw::diff(scene, layout, state, pointer, colors);
    }
}

/// The wash behind an added or removed line: the success colour at 14%, the failure colour at 12%.
pub(in crate::app) fn diff_fill(kind: DiffKind) -> UiColor {
    match kind {
        DiffKind::Add => tokens::diff_wash(true),
        DiffKind::Del => tokens::diff_wash(false),
        _ => NONE,
    }
}

pub(in crate::app) fn diff_text(kind: DiffKind, colors: ChromeColors) -> UiColor {
    match kind {
        DiffKind::Add => tokens::diff_ink(true, colors.dark),
        DiffKind::Del => tokens::diff_ink(false, colors.dark),
        DiffKind::Hunk => t3(colors),
        DiffKind::Context => colors.text,
    }
}

fn draw_files(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let files = &state.files;
    if files.dir.is_empty() {
        empty(
            scene,
            layout,
            "No folder",
            "The focused pane has no folder yet.",
            colors,
        );
        return;
    }
    if files.denied {
        empty(
            scene,
            layout,
            "Folder not allowed",
            "Seyal only browses folders you allow. Press \u{23ce} to allow this one.",
            colors,
        );
        return;
    }
    if let Some(error) = &files.error {
        empty(scene, layout, "Can't read this folder", error, colors);
        return;
    }
    let shown_path = shorten_path(
        &crate::app::tabstrip::tilde_path(&files.dir),
        (layout.title[2] / 6.4) as usize,
    );
    kit::section_header(
        scene,
        [
            layout.title[0] - 4.0,
            layout.title[1],
            layout.title[2] + 8.0,
            layout.title[3],
        ],
        &shown_path,
        None,
        None,
        kit::HeaderStyle::Group,
        colors,
    );
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let parent = usize::from(files.has_parent());
    let visible = layout.list_rows();
    let last = files.row_count().min(files.first + visible);
    let mut ring = None;
    for n in files.first..last {
        let r = [
            layout.list[0],
            layout.list[1] + (n - files.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let (name, dir) = if n < parent {
            ("..".to_owned(), true)
        } else {
            let e = &files.entries[n - parent];
            (e.name.clone(), e.dir)
        };
        let selected = n == files.selected;
        file_row(
            scene,
            r,
            TileKind::Action(if dir { "folder" } else { "logs" }),
            &name,
            "",
            dir || selected,
            selected || contains(r, pointer),
            colors,
        );
        if keyed && selected {
            ring = Some(r);
        }
    }
    if let Some(r) = ring {
        kit::row_focus_ring(scene, r, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        files.first,
        last.saturating_sub(files.first),
        files.row_count(),
        colors.surface,
        colors,
    );
    if files.entries.is_empty() {
        let used = parent as f32 * LIST_ROW;
        kit::empty_state(
            scene,
            [
                layout.list[0],
                layout.list[1] + used,
                layout.list[2],
                (layout.list[3] - used).max(0.0),
            ],
            TileKind::Action("folder"),
            "Empty folder",
            "",
            None,
            colors,
        );
    }
}

// ---------------------------------------------------------------- activity

fn chip_colors(tone: ChipTone, colors: ChromeColors) -> (UiColor, UiColor) {
    let status = match tone {
        ChipTone::Need => Status::AwaitingInput,
        ChipTone::Run => Status::Running,
        ChipTone::Work => Status::Working,
        ChipTone::Bad => Status::Failed,
    };
    let base = colors.status_color(status);
    ([base[0], base[1], base[2], 40], colors.status_ink(status))
}

/// The width of the chip [`chip`] draws for `label`.
pub(in crate::app) fn chip_width(label: &str) -> f32 {
    7.0 + 6.0 + 5.0 + kit::text_width_w(label, 10.5, kit::Weight::Semibold) + 7.0
}

/// Draws the chip right-aligned at `right` on the row's first line; returns its width.
pub(in crate::app) fn chip(
    scene: &mut UiScene,
    right: f32,
    mid_y: f32,
    label: &str,
    tone: ChipTone,
    colors: ChromeColors,
) -> f32 {
    let (wash, ink) = chip_colors(tone, colors);
    let width = chip_width(label);
    let rect = [right - width, mid_y - 9.0, width, 18.0];
    scene.shape(UiShape {
        rect,
        fill: wash,
        border_width: Some(0.0),
        radii: [9.0; 4],
        ..UiShape::default()
    });
    if tone == ChipTone::Run {
        // A plain process retains its original activity dot.
        scene.shape(UiShape {
            rect: [rect[0] + 7.0, mid_y - 3.0, 6.0, 6.0],
            fill: ink,
            border_width: Some(0.0),
            radii: [3.0; 4],
            ..UiShape::default()
        });
    } else {
        let status = match tone {
            ChipTone::Need => Status::AwaitingInput,
            ChipTone::Work => Status::Working,
            ChipTone::Bad => Status::Failed,
            ChipTone::Run => unreachable!(),
        };
        kit::state_mark(
            scene,
            [rect[0] + 8.5, mid_y],
            status,
            kit::MarkSize::List,
            colors,
        );
    }
    text(
        scene,
        [rect[0] + 18.0, rect[1], width - 18.0, 18.0],
        label,
        10.5,
        ink,
        TextStyle {
            semibold: true,
            ..TextStyle::default()
        },
    );
    width
}

fn draw_act_row(scene: &mut UiScene, rect: Rect, row: &ActRow, lit: bool, colors: ChromeColors) {
    let [x, y, w, _] = rect;
    if lit {
        scene.shape(UiShape {
            rect,
            fill: tokens::hover(colors.dark),
            border_width: Some(0.0),
            radii: [10.0; 4],
            ..UiShape::default()
        });
    }
    kit::glyph_tile(
        scene,
        [x + 8.0 + 4.0, y + (ACT_ROW - ACT_TILE) * 0.5],
        ACT_TILE,
        TileKind::Process(row.tile.as_deref()),
        None,
        colors.surface,
        colors,
    );
    let left = x + 8.0 + 26.0 + 9.0;
    let right = x + w - 8.0;
    let line_y = y + 9.0;
    let mut room = right - left;
    if let Some((label, tone)) = &row.chip {
        let used = chip(scene, right, line_y + 8.0, label, *tone, colors);
        room -= used + 9.0;
    } else if let Some(age) = &row.age {
        let age_w = kit::text_width(age, 11.0) + 4.0;
        text(
            scene,
            [right - age_w, line_y, age_w, 16.0],
            age,
            11.0,
            t3(colors),
            TextStyle {
                right: true,
                ..TextStyle::default()
            },
        );
        room -= age_w + 9.0;
    }
    text(
        scene,
        [left, line_y, room.max(0.0), 16.0],
        &row.name,
        12.5,
        colors.text,
        TextStyle {
            medium: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    text(
        scene,
        [left, line_y + 17.0, (right - left).max(0.0), 14.0],
        &row.sub,
        11.0,
        t2(colors),
        TextStyle::default(),
    );
}

fn draw_activity(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let rows = state.act_rows();
    let items = state.act_items();
    if rows.is_empty() {
        let (title, detail) = state.activity.runs_notice.as_deref().map_or(
            (
                "No agent activity",
                "Background work and past agent runs show up here.",
            ),
            |notice| ("Run history unavailable", notice),
        );
        kit::empty_state(
            scene,
            layout.list,
            TileKind::Notice,
            title,
            detail,
            None,
            colors,
        );
        return;
    }
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let first = state.act_first.min(items.len().saturating_sub(1));
    let window = act_window(&items, first, layout.list[3]);
    let mut ring = None;
    let mut selectable_shown = 0;
    for (_, y, item) in &window {
        let at = [
            layout.list[0],
            layout.list[1] + y,
            layout.list[2],
            act_height(*item),
        ];
        match item {
            ActItem::Caption(title) => {
                kit::section_header(
                    scene,
                    [at[0] - 4.0, at[1], at[2] + 8.0, at[3]],
                    title,
                    None,
                    None,
                    kit::HeaderStyle::Caption(None),
                    colors,
                );
            }
            ActItem::Row(n) => {
                selectable_shown += 1;
                let Some(row) = rows.get(*n) else { continue };
                // No row is selected until the keyboard is used here (as in Files and Changes).
                let selected = keyed && *n == state.act_sel;
                draw_act_row(scene, at, row, selected || contains(at, pointer), colors);
                if selected {
                    ring = Some(at);
                }
            }
        }
    }
    if let Some(r) = ring {
        kit::row_focus_ring(scene, r, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        first,
        window.len(),
        items.len(),
        colors.surface,
        colors,
    );
    let _ = selectable_shown;
}
