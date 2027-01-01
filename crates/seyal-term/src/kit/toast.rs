use super::*;

pub(in crate::app) const TOAST_WIDTH: f32 = 330.0;
pub(in crate::app) const TOAST_EDGE: f32 = 22.0;
const TOAST_PAD: f32 = 13.0;
const TOAST_GAP: f32 = 8.0;
const TOAST_TILE: f32 = super::super::icon_metrics::TILE_PROMINENT;
const TOAST_CLOSE: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ToastKind {
    /// An agent waits: Jump (Primary, with the chord) and Later.
    Attention,
    /// An agent finished (its turn or its run): Jump and Later, with the agent's tile and no
    /// waiting mark.
    Finished,
    /// An agent failed: Jump and Later, with the agent's tile and the failure mark.
    Failed,
    /// Information: Dismiss, and Details when there is detail.
    Info,
    Release,
    /// A failure: like information, with the alert tile.
    Problem,
}

impl ToastKind {
    /// The toast is about an agent: it offers Jump and Later.
    pub(in crate::app) fn is_agent(self) -> bool {
        matches!(self, Self::Attention | Self::Finished | Self::Failed)
    }
}

/// What a toast says.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct ToastSpec<'a> {
    pub kind: ToastKind,
    /// The program whose tile an attention toast carries (empty: the neutral tile).
    pub program: &'a str,
    pub title: &'a str,
    /// The body, usually from [`toast_body`].
    pub body: &'a str,
    /// The second button on a non-agent toast, when one is available.
    pub secondary: Option<&'a str>,
    /// The jump chord shown on Jump, already formatted by [`format_chord`].
    pub jump_chord: Option<&'a str>,
}

/// Where the parts of one toast are.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ToastLayout {
    pub rect: UiRect,
    pub tile: UiRect,
    pub title: UiRect,
    pub body: Vec<(UiRect, String)>,
    pub close: UiRect,
    /// Jump, or Dismiss.
    pub first: UiRect,
    /// Later, or Details (only when present).
    pub second: Option<UiRect>,
}

/// The body of a toast: `workspace › tab · message`, leaving out what is empty.
pub(in crate::app) fn toast_body(workspace: &str, tab: &str, message: &str) -> String {
    let place = match (workspace.is_empty(), tab.is_empty()) {
        (false, false) => format!("{workspace} \u{203a} {tab}"),
        (false, true) => workspace.to_owned(),
        (true, false) => tab.to_owned(),
        (true, true) => String::new(),
    };
    match (place.is_empty(), message.is_empty()) {
        (false, false) => format!("{place} \u{b7} {message}"),
        (false, true) => place,
        (true, _) => message.to_owned(),
    }
}

/// Stacks toasts bottom-right of `workspace` (the pane area), 22 pt from its edges and
/// `bottom_clearance` higher still (so the stack can sit above the pane-close strip). `specs` run
/// oldest to newest and the newest is lowest. The result is in the same order as `specs`.
pub(in crate::app) fn toast_layout(
    workspace: UiRect,
    bottom_clearance: f32,
    specs: &[ToastSpec<'_>],
) -> Vec<ToastLayout> {
    let width = TOAST_WIDTH.min((workspace[2] - 2.0 * TOAST_EDGE).max(0.0));
    let x = workspace[0] + workspace[2] - TOAST_EDGE - width;
    let mut bottom = workspace[1] + workspace[3] - TOAST_EDGE - bottom_clearance;
    let text_x = x + TOAST_PAD + TOAST_TILE + 10.0;
    let text_w = (x + width - TOAST_PAD - TOAST_CLOSE - 6.0 - text_x).max(0.0);
    let mut out = Vec::with_capacity(specs.len());
    for spec in specs.iter().rev() {
        let lines = if spec.body.is_empty() {
            Vec::new()
        } else {
            let lines = if spec.kind == ToastKind::Release {
                ((workspace[3] - 100.0) / 17.0).clamp(1.0, 16.0) as usize
            } else {
                4
            };
            wrap_lines(spec.body, text_w, 12.0, lines)
        };
        let height =
            TOAST_PAD + 18.0 + lines.len() as f32 * 17.0 + TOAST_GAP + BUTTON_HEIGHT + TOAST_PAD;
        let rect = [x, bottom - height, width, height];
        let buttons_y = rect[1] + height - TOAST_PAD - BUTTON_HEIGHT;
        let (first_label, second_label) = if spec.kind.is_agent() {
            ("Jump", Some("Later"))
        } else {
            ("Dismiss", spec.secondary)
        };
        let first_w = button_width(
            first_label,
            spec.jump_chord.filter(|_| spec.kind.is_agent()),
            false,
        );
        let first = [text_x, buttons_y, first_w, BUTTON_HEIGHT];
        let second = second_label.map(|l| {
            [
                first[0] + first[2] + 6.0,
                buttons_y,
                button_width(l, None, false),
                BUTTON_HEIGHT,
            ]
        });
        let body = lines
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                (
                    [
                        text_x,
                        rect[1] + TOAST_PAD + 18.0 + i as f32 * 17.0,
                        text_w,
                        17.0,
                    ],
                    line,
                )
            })
            .collect();
        out.push(ToastLayout {
            rect,
            tile: [x + TOAST_PAD, rect[1] + TOAST_PAD, TOAST_TILE, TOAST_TILE],
            title: [text_x, rect[1] + TOAST_PAD, text_w, 18.0],
            body,
            close: [
                x + width - TOAST_PAD - TOAST_CLOSE,
                rect[1] + TOAST_PAD - 2.0,
                TOAST_CLOSE,
                TOAST_CLOSE,
            ],
            first,
            second,
        });
        bottom = rect[1] - TOAST_GAP;
    }
    out.reverse();
    out
}

/// What the pointer or keyboard is on in a toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct ToastHot {
    pub close: bool,
    pub first: ButtonState,
    pub second: ButtonState,
}

/// Draws one toast laid out by [`toast_layout`].
pub(in crate::app) fn toast(
    scene: &mut UiScene,
    spec: &ToastSpec<'_>,
    layout: &ToastLayout,
    hot: ToastHot,
    colors: ChromeColors,
) {
    popover_surface(scene, layout.rect, Radius::Popover, colors);
    let process = TileKind::Process(Some(spec.program).filter(|p| !p.is_empty()));
    let (kind, status) = match spec.kind {
        // The title already says it needs the person; the tile carries no status dot.
        ToastKind::Attention => (process, None),
        ToastKind::Finished => (process, None),
        ToastKind::Failed => (process, Some(Status::Failed)),
        ToastKind::Info | ToastKind::Release => (TileKind::Notice, None),
        ToastKind::Problem => (TileKind::Problem, None),
    };
    glyph_tile(
        scene,
        [layout.tile[0], layout.tile[1]],
        layout.tile[2],
        kind,
        status,
        surface_fill(colors),
        colors,
    );
    label(
        scene,
        layout.title,
        spec.title,
        13.0,
        colors.text,
        Weight::Semibold,
        Align::Left,
    );
    for (rect, line) in &layout.body {
        label(
            scene,
            *rect,
            line,
            12.0,
            tokens::text_secondary(colors.dark),
            Weight::Regular,
            Align::Left,
        );
    }
    if hot.close {
        fill_shape(
            scene,
            layout.close,
            tokens::RADIUS_BUTTON,
            tokens::hover(colors.dark),
        );
    }
    chrome::icon(
        scene,
        [
            layout.close[0] + layout.close[2] * 0.5,
            layout.close[1] + layout.close[3] * 0.5,
        ],
        Icon::Close,
        tokens::text_tertiary(colors.dark),
    );
    let attention = spec.kind.is_agent();
    pill_button(
        scene,
        layout.first,
        if attention { "Jump" } else { "Dismiss" },
        if attention {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        },
        hot.first,
        spec.jump_chord.filter(|_| attention),
        colors,
    );
    if let Some(second) = layout.second {
        pill_button(
            scene,
            second,
            if attention {
                "Later"
            } else {
                spec.secondary.unwrap_or("")
            },
            if attention {
                ButtonKind::Secondary
            } else {
                ButtonKind::Plain
            },
            hot.second,
            None,
            colors,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// K11 tooltip
// ---------------------------------------------------------------------------------------------

/// Draws a tooltip with its top-left at `anchor`, moved to stay inside `bounds`. `chord` (already
/// formatted) follows the text, dimmed. Returns the rect drawn.
pub(in crate::app) fn tooltip(
    scene: &mut UiScene,
    anchor: [f32; 2],
    text: &str,
    chord: Option<&str>,
    bounds: UiRect,
) -> UiRect {
    let text_w = text_width(text, 11.5);
    let chord_w = chord.map_or(0.0, |c| 8.0 + text_width(c, 11.5));
    let (w, h) = (text_w + chord_w + 18.0, 11.5 + 10.0 + 4.0);
    let x = anchor[0].min(bounds[0] + bounds[2] - w).max(bounds[0]);
    let y = anchor[1].min(bounds[1] + bounds[3] - h).max(bounds[1]);
    let rect = [x, y, w, h];
    scene.shape(UiShape {
        rect,
        fill: [30, 31, 36, 240],
        border_width: Some(0.0),
        radii: [8.0; 4],
        shadows: [
            UiShadow {
                color: [0, 0, 0, 64],
                offset: [0.0, 4.0],
                blur: 7.0,
                spread: 0.0,
            },
            UiShadow::default(),
        ],
        ..UiShape::default()
    });
    let ink = [0xf2, 0xf2, 0xf5, 255];
    label(
        scene,
        [x + 9.0, y, text_w + 2.0, h],
        text,
        11.5,
        ink,
        Weight::Regular,
        Align::Left,
    );
    if let Some(chord) = chord {
        label(
            scene,
            [x + 9.0 + text_w + 8.0, y, w - 18.0 - text_w - 8.0, h],
            chord,
            11.5,
            with_alpha(ink, 153),
            Weight::Regular,
            Align::Left,
        );
    }
    rect
}
