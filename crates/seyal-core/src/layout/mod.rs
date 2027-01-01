//! Workspace / tab / pane model: a pure data structure, serializable for restoration.
//! Panes reference sessions by id; the model never owns processes.

use serde::{Deserialize, Serialize};

use crate::agents::titles::AgentPlacementTitle;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    /// Children side by side.
    Right,
    /// Children stacked.
    Down,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InsertScheme {
    #[default]
    Alternating,
    Spiral,
    LongestSide,
    AspectSensitive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    #[default]
    Bsp,
    MasterStack,
    Columns,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Node {
    Pane {
        pane: String,
    },
    Split {
        dir: Dir,
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    pub id: String,
    pub session: String,
    pub title: String,
    #[serde(default)]
    pub title_override: Option<String>,
    /// A placement label tracks the agent name until someone sets the pane title explicitly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent_placement_title: Option<AgentPlacementTitle>,
    /// Explicitly retained, user-provided objective/context. It is private pane state: broad
    /// layout projections, templates and exports intentionally omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    #[serde(default)]
    pub selected: bool,
    /// Set when the pane was brought back after a daemon restart (the original process ended).
    #[serde(default)]
    pub note: Option<String>,
    /// A short symbol the person chose for the pane header (up to 8 characters).
    #[serde(default)]
    pub icon: Option<String>,
    /// Last known working directory of the pane's shell (OSC 7, or the process's own on Linux);
    /// a cold restart starts the new shell there when it still exists.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Historical saved-host location for a pane launched with a saved profile. Cold restore
    /// keeps this label for display while the restored process itself is local.
    #[serde(default)]
    pub saved_host: Option<SavedHost>,
    /// The environment label the pane was opened with (CONN-004), by name. Kept for restore and
    /// handoff; whether it protects the pane is read from the current label set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHost {
    pub id: String,
    pub label: String,
    /// Exact execution endpoint used at launch; later opens use the current profile instead.
    pub endpoint: String,
}

impl Tab {
    /// An empty tab with the default layout settings.
    pub(crate) fn blank(id: String, name: &str) -> Self {
        Tab {
            id,
            name: name.into(),
            name_is_custom: false,
            collapsed: None,
            root: None,
            focus: None,
            zoomed: None,
            insert_scheme: InsertScheme::default(),
            layout_mode: LayoutMode::Bsp,
            master_ratio: 0.6,
            column_width: 0.5,
            scroll_offset: 0,
            previous_root: None,
            split_preselect: None,
            gap_cells: 0,
            focus_history: Vec::new(),
            autobalance: None,
            zoomed_by: None,
            floating: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub name_is_custom: bool,
    /// The sidebar disclosure override. Unset follows the active tab.
    #[serde(default)]
    pub collapsed: Option<bool>,
    pub root: Option<Node>,
    pub focus: Option<String>,
    /// A pane expanded to fill the tab.
    pub zoomed: Option<String>,
    #[serde(default)]
    pub insert_scheme: InsertScheme,
    #[serde(default)]
    pub layout_mode: LayoutMode,
    #[serde(default)]
    pub master_ratio: f32,
    #[serde(default)]
    pub column_width: f32,
    #[serde(default)]
    pub scroll_offset: usize,
    #[serde(default)]
    pub previous_root: Option<Node>,
    #[serde(default)]
    pub split_preselect: Option<Dir>,
    #[serde(default)]
    pub gap_cells: u16,
    /// Panes focused before the current one, oldest first (bounded).
    #[serde(default)]
    pub focus_history: Vec<String>,
    /// Rebalance every split whenever panes are added or removed.
    #[serde(default)]
    pub autobalance: Option<bool>,
    /// The client that zoomed the zoomed pane.
    #[serde(default)]
    pub zoomed_by: Option<String>,
    /// A pane popped out of the tiling to float above it. The pane keeps its place in `root`
    /// (so its spot is there to dock back to, and older builds that ignore this field still tile
    /// it); the tiles are laid out as if it were absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<Floating>,
}

/// The one floating pane of a tab and where it sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Floating {
    pub pane: String,
    /// x, y, width, height as fractions of the tab area, so it survives window resizes.
    pub rect: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    /// An explicit #RRGGBB swatch. Unset follows the client palette.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disclosure_set: bool,
    #[serde(default)]
    pub quick_slot: Option<u8>,
    /// Directory new shells in this workspace start in.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Variables added to the environment of new shells in this workspace.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub workspaces: Vec<Workspace>,
    pub panes: Vec<Pane>,
    pub active_workspace: usize,
    next: u64,
    #[serde(default)]
    pub templates: std::collections::BTreeMap<String, Option<Node>>,
    /// Keep the 1.0.0 slot-tree map readable in both directions.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    scrolling_templates: std::collections::BTreeMap<String, f32>,
    #[serde(skip)]
    template_versions: std::collections::BTreeMap<String, u64>,
    #[serde(skip)]
    next_template_version: u64,
    #[serde(default)]
    pub session_names: std::collections::BTreeMap<String, String>,
    /// A notice suppressed when the initial workspace was created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) initial_suppressed_notice: Option<String>,
    /// Tabs in the order they were shown, for back/forward (not persisted).
    #[serde(skip)]
    tab_history: Vec<String>,
    #[serde(skip)]
    tab_cursor: usize,
    /// The template last loaded or cycled to, per tab (not persisted).
    #[serde(skip)]
    template_last: std::collections::BTreeMap<String, String>,
    /// Pane ids handed out ahead of the pane (session id -> pane id), so a shell can be told
    /// its pane at start. Taken by the next pane created for that session (not persisted).
    #[serde(skip)]
    reserved: std::collections::BTreeMap<String, String>,
    /// How far ids may be issued, and how to make more durable (not persisted).
    #[serde(skip)]
    ids: IdLimit,
}

/// Records a durable id mark covering at least `need` (the highest id number an action needs)
/// and returns the mark written, or why it could not (`LayoutError::Unavailable`).
pub type IdReserve = std::sync::Arc<dyn Fn(u64) -> Result<u64, LayoutError> + Send + Sync>;

/// The highest id number a durable mark covers, and the hook that raises it. With no hook (no
/// state directory) ids are issued freely. Not layout state: models compare equal whatever it is.
#[derive(Clone, Default)]
pub(crate) struct IdLimit {
    ceiling: u64,
    reserve: Option<IdReserve>,
}

impl PartialEq for IdLimit {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for IdLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdLimit")
            .field("ceiling", &self.ceiling)
            .field("limited", &self.reserve.is_some())
            .finish()
    }
}

const TAB_HISTORY_MAX: usize = 64;
const FOCUS_HISTORY_MAX: usize = 32;

#[derive(Debug, PartialEq, Eq)]
pub enum LayoutError {
    NotFound(String),
    Invalid(String),
    /// No id is reserved: its mark could not be recorded. Nothing was changed.
    Unavailable(String),
}

type R<T> = Result<T, LayoutError>;

impl LayoutError {
    /// The reply for this error: the one mapping every caller uses.
    pub(crate) fn into_error(self) -> crate::proto::ErrorBody {
        use crate::runtime::err;
        match self {
            LayoutError::NotFound(m) => err("not_found", m),
            LayoutError::Invalid(m) => err("invalid_params", m),
            LayoutError::Unavailable(m) => err("unavailable", m),
        }
    }
}

/// Longest tab or workspace name, in bytes (a listing of many tabs must stay under a reply).
pub const MAX_NAME: usize = 128;

/// Longest pane title, in bytes.
pub const MAX_TITLE: usize = 256;

/// Deepest a split tree may nest. Each level adds JSON nesting to `layout.get`; past the
/// protocol's `MAX_JSON_DEPTH` (64) the reply becomes unreadable. This is the deepest tree that
/// still reads; a split beyond it is refused rather than left to make the layout unreadable.
pub const MAX_SPLIT_DEPTH: usize = 56;

/// Cuts `s` to at most `max` bytes on a character boundary.
fn clamp(s: &mut String, max: usize) {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
}

impl Model {
    /// Public topology and broad exports exclude the private objective of every pane, even
    /// when their reader could request individual notes with a more specific action.
    pub(crate) fn public_layout(&self) -> serde_json::Value {
        let mut model = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        if let Some(object) = model.as_object_mut() {
            object.remove("initial_suppressed_notice");
        }
        if let Some(panes) = model["panes"].as_array_mut() {
            for pane in panes {
                if let Some(object) = pane.as_object_mut() {
                    object.remove("objective");
                }
            }
        }
        model
    }

    /// Shortens names and titles that are over their limits (a layout written before the limits
    /// existed, or edited by hand): one over-long name could make the layout too large to list,
    /// and a window that cannot read the layout cannot be used to fix it.
    pub fn clamp_text(&mut self) {
        for w in &mut self.workspaces {
            clamp(&mut w.name, MAX_NAME);
            for t in &mut w.tabs {
                clamp(&mut t.name, MAX_NAME);
            }
        }
        for p in &mut self.panes {
            clamp(&mut p.title, MAX_TITLE);
            if let Some(t) = &mut p.title_override {
                clamp(t, MAX_TITLE);
            }
            if let Some(text) = &mut p.objective {
                clamp(text, MAX_OBJECTIVE);
                *text = text
                    .chars()
                    .map(|ch| if unsafe_objective_char(ch) { ' ' } else { ch })
                    .collect();
            }
        }
    }
}

fn unsafe_objective_char(ch: char) -> bool {
    (ch.is_control() && ch != '\n' && ch != '\t')
        || matches!(ch,'\u{200B}'..='\u{200F}'|'\u{202A}'..='\u{202E}'|'\u{2066}'..='\u{2069}'|'\u{FEFF}')
}

/// Longest explicitly retained pane objective, in UTF-8 bytes.
pub const MAX_OBJECTIVE: usize = 1024;

/// A tab or workspace name: 1..=128 bytes, no control characters.
pub(crate) fn check_name(name: &str) -> R<()> {
    if name.is_empty() || name.len() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(LayoutError::Invalid(format!(
            "name is 1..={MAX_NAME} bytes without control characters"
        )));
    }
    Ok(())
}

fn nf<T>(what: &str, id: &str) -> R<T> {
    Err(LayoutError::NotFound(format!("no {what} {id}")))
}

pub(crate) mod ext;
mod float;
mod modes;
pub(crate) use modes::split_direction;
mod movement;
mod ops;
mod templates;
pub(crate) use templates::SavedTemplate;
mod tree;
mod workspace;

impl Tab {
    fn set_focus(&mut self, pane: &str) {
        if let Some(old) = self.focus.take()
            && old != pane
        {
            self.focus_history.retain(|p| p != &old);
            self.focus_history.push(old);
            if self.focus_history.len() > FOCUS_HISTORY_MAX {
                self.focus_history.remove(0);
            }
        }
        self.focus = Some(pane.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> (Model, String, String, String) {
        let mut m = Model::default();
        let w = m.create_workspace("main").unwrap();
        let (t, p) = m.create_tab(&w, "one", "s1").unwrap();
        (m, w, t, p)
    }

    #[test]
    fn split_tiles_and_close_gives_space_back() {
        let (mut m, _, t, p1) = model();
        let p2 = m.split(&p1, Dir::Right, 0.5, "s2").unwrap();
        let p3 = m.split(&p2, Dir::Down, 0.25, "s3").unwrap();
        let r = m.tab_rects(&t).unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], (p1.clone(), [0.0, 0.0, 0.5, 1.0]));
        assert_eq!(r[1].1, [0.5, 0.0, 0.5, 0.25]);
        let (s, empty) = m.close_pane(&p3).unwrap();
        assert_eq!((s.as_str(), empty), ("s3", false));
        assert_eq!(m.tab_rects(&t).unwrap()[1].1, [0.5, 0.0, 0.5, 1.0]);
    }

    #[test]
    fn retile_moves_existing_pane_to_edge_without_replacing_process_identity() {
        let (mut m, _, t, p1) = model();
        let p2 = m.split(&p1, Dir::Right, 0.5, "s2").unwrap();
        m.retile_pane(&p1, &p2, "top").unwrap();
        let rects = m.tab_rects(&t).unwrap();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0], (p1.clone(), [0.0, 0.0, 1.0, 0.5]));
        assert_eq!(rects[1], (p2.clone(), [0.0, 0.5, 1.0, 0.5]));
        assert_eq!(m.panes.iter().find(|p| p.id == p1).unwrap().session, "s1");
        assert_eq!(m.panes.iter().find(|p| p.id == p2).unwrap().session, "s2");
        assert!(m.retile_pane(&p1, &p2, "diagonal").is_err());
    }

    #[test]
    fn split_is_refused_past_the_depth_cap_and_layout_stays_serializable() {
        let (mut m, _, t, p1) = model();
        // Split the freshly created pane repeatedly; each split goes one level deeper.
        let mut target = p1;
        for i in 0..MAX_SPLIT_DEPTH {
            target = m
                .split(&target, Dir::Right, 0.5, &format!("s{i}"))
                .unwrap_or_else(|e| panic!("split {i} should fit: {e:?}"));
        }
        // The next split would exceed the cap and is refused, leaving the model unchanged.
        let panes_before = m.panes.len();
        assert!(matches!(
            m.split(&target, Dir::Right, 0.5, "overflow"),
            Err(LayoutError::Invalid(_))
        ));
        assert_eq!(
            m.panes.len(),
            panes_before,
            "refused split must not add a pane"
        );
        // The deepest tree the cap allows still serializes within the protocol's JSON depth limit.
        let root = m
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|tab| tab.id == t)
            .and_then(|tab| tab.root.as_ref())
            .unwrap();
        let bytes = serde_json::to_vec(root).unwrap();
        assert!(
            !seyal_protocol::limits::json_too_deep(&bytes, seyal_protocol::limits::MAX_JSON_DEPTH),
            "layout tree nests within the protocol JSON depth limit"
        );
    }

    #[test]
    fn moving_and_restoring_panes_preserve_the_split_depth_cap() {
        let (mut m, w, t, first) = model();
        let mut deepest = m.split(&first, Dir::Right, 0.5, "right").unwrap();
        let side = m.split(&first, Dir::Down, 0.5, "side").unwrap();
        for level in 1..MAX_SPLIT_DEPTH {
            deepest = m
                .split(&deepest, Dir::Down, 0.5, &format!("deep{level}"))
                .unwrap();
        }
        let (_, elsewhere) = m.create_tab(&w, "Other", "elsewhere").unwrap();

        let before = m.clone();
        assert!(matches!(
            m.retile_pane(&side, &deepest, "right"),
            Err(LayoutError::Invalid(_))
        ));
        assert!(matches!(
            m.move_pane(&elsewhere, &t),
            Err(LayoutError::Invalid(_))
        ));
        assert_eq!(m, before);

        m.template_save("deep", &t).unwrap();
        m.set_master_stack(&t, 0.6).unwrap();
        let extra = m.split(&first, Dir::Right, 0.5, "extra").unwrap();
        let before = m.clone();
        assert!(matches!(
            m.set_master_stack(&t, 0.6),
            Err(LayoutError::Invalid(_))
        ));
        assert!(matches!(
            m.template_load("deep", &t),
            Err(LayoutError::Invalid(_))
        ));
        assert_eq!(m, before);

        m.close_pane(&extra).unwrap();
        m.set_master_stack(&t, 0.6).unwrap();
        assert_eq!(m.tab_ref(&t).unwrap().layout_mode, LayoutMode::Bsp);
    }

    #[test]
    fn master_stack_sizes_the_stacked_panes_evenly() {
        let (mut m, _, t, p1) = model();
        let p2 = m.split(&p1, Dir::Right, 0.5, "s2").unwrap();
        let p3 = m.split(&p2, Dir::Down, 0.5, "s3").unwrap();
        let p4 = m.split(&p3, Dir::Down, 0.5, "s4").unwrap();
        m.set_master_stack(&t, 0.5).unwrap();
        let rects = m.tab_rects(&t).unwrap();
        let h = |id: &str| rects.iter().find(|(pid, _)| pid == id).unwrap().1[3];
        let (h2, h3, h4) = (h(&p2), h(&p3), h(&p4));
        assert!(
            (h2 - h3).abs() < 1e-5 && (h3 - h4).abs() < 1e-5,
            "stacked panes should be equal height, got {h2} {h3} {h4}"
        );
    }

    #[test]
    fn a_named_master_gets_the_large_place_and_a_new_pane_an_equal_share() {
        let (mut m, _, t, p1) = model();
        let p2 = m.split(&p1, Dir::Right, 0.5, "s2").unwrap();
        let p3 = m.split(&p2, Dir::Down, 0.5, "s3").unwrap();
        m.set_master_stack_in(&t, 0.6, false, Some(&p3)).unwrap();
        let check = |m: &Model, master: &str, rest: &[&String]| {
            let rects = m.tab_rects(&t).unwrap();
            let rect = |id: &str| rects.iter().find(|(pid, _)| pid == id).unwrap().1;
            assert!((rect(master)[2] - 0.6).abs() < 1e-5, "{rects:?}");
            assert!((rect(master)[3] - 1.).abs() < 1e-5, "{rects:?}");
            for id in rest {
                let share = 1. / rest.len() as f32;
                assert!((rect(id)[3] - share).abs() < 1e-5, "{id}: {rects:?}");
            }
        };
        check(&m, &p3, &[&p1, &p2]);
        // Spiral inserts before the target on the fourth pane; the master keeps its place.
        let before = m.shapes();
        let spiral = m
            .auto_split_with(&p3, "spiral", None, Some(InsertScheme::Spiral))
            .unwrap();
        m.settle_topology(&before, true);
        check(&m, &p3, &[&p1, &p2, &spiral]);
        let before = m.shapes();
        m.close_pane(&spiral).unwrap();
        m.settle_topology(&before, true);
        let before = m.shapes();
        let p4 = m.split(&p2, Dir::Down, 0.5, "s4").unwrap();
        m.settle_topology(&before, true);
        check(&m, &p3, &[&p1, &p2, &p4]);
        // Splitting the master adds to the stack, on either side of it.
        let before = m.shapes();
        let p5 = m.split_toward(&p3, "right", 0.5, "s5").unwrap();
        m.settle_topology(&before, true);
        let before = m.shapes();
        let p6 = m.split_toward(&p3, "left", 0.5, "s6").unwrap();
        m.settle_topology(&before, true);
        check(&m, &p3, &[&p1, &p2, &p4, &p5, &p6]);
        // Closing the master hands its place to the next pane, down to two panes.
        for left in (1..5).rev() {
            let mut ids = Vec::new();
            m.tab_ref(&t)
                .unwrap()
                .root
                .as_ref()
                .unwrap()
                .panes(&mut ids);
            let before = m.shapes();
            m.close_pane(&ids[0]).unwrap();
            m.settle_topology(&before, true);
            let rest: Vec<_> = ids[2..].iter().collect();
            assert_eq!(rest.len(), left);
            check(&m, &ids[1], &rest);
        }
    }

    #[test]
    fn bad_input_is_rejected() {
        let (mut m, _, _, p) = model();
        assert!(matches!(
            m.split(&p, Dir::Right, 0.0, "s"),
            Err(LayoutError::Invalid(_))
        ));
        assert!(matches!(
            m.split("nope", Dir::Right, 0.5, "s"),
            Err(LayoutError::NotFound(_))
        ));
    }

    #[test]
    fn zoom_fills_the_tab_and_restores_the_split() {
        let (mut m, _, t, p1) = model();
        let p2 = m.split(&p1, Dir::Right, 0.5, "s2").unwrap();
        let tiled = m.tab_rects(&t).unwrap();
        m.zoom(&p2, true).unwrap();
        assert_eq!(
            m.tab_rects(&t).unwrap(),
            vec![(p2.clone(), [0.0, 0.0, 1.0, 1.0])]
        );
        m.zoom(&p2, false).unwrap();
        assert_eq!(m.tab_rects(&t).unwrap(), tiled);
    }

    #[test]
    fn survives_serialization() {
        let (mut m, _, _, p) = model();
        m.split(&p, Dir::Down, 0.3, "s2").unwrap();
        let back: Model = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn closing_workspace_returns_all_its_panes() {
        let (mut m, w, _, p) = model();
        m.split(&p, Dir::Right, 0.5, "s2").unwrap();
        assert_eq!(m.close_workspace(&w).unwrap().len(), 2);
        assert!(m.panes.is_empty());
    }

    #[test]
    fn closing_or_moving_an_earlier_tab_or_workspace_keeps_focus_on_the_active_one() {
        // Closing a workspace before the active one must not shift focus to a different workspace.
        let mut m = Model::default();
        let w0 = m.create_workspace("a").unwrap();
        let _w1 = m.create_workspace("b").unwrap();
        let w2 = m.create_workspace("c").unwrap();
        m.active_workspace = m.workspaces.iter().position(|w| w.id == w2).unwrap();
        m.close_workspace(&w0).unwrap();
        assert_eq!(m.workspaces[m.active_workspace].id, w2);

        // Closing a tab before the active one must not move focus to a different tab.
        let mut m = Model::default();
        let w = m.create_workspace("a").unwrap();
        let (t0, _) = m.create_tab(&w, "t0", "s0").unwrap();
        let (_t1, _) = m.create_tab(&w, "t1", "s1").unwrap();
        let (t2, _) = m.create_tab(&w, "t2", "s2").unwrap();
        let wi = |m: &Model| m.workspaces.iter().position(|x| x.id == w).unwrap();
        let i = wi(&m);
        m.workspaces[i].active_tab = m.workspaces[i]
            .tabs
            .iter()
            .position(|t| t.id == t2)
            .unwrap();
        m.close_tab(&t0).unwrap();
        let i = wi(&m);
        assert_eq!(m.workspaces[i].tabs[m.workspaces[i].active_tab].id, t2);

        // Moving a tab out of the source workspace from before its active tab keeps the focus.
        let mut m = Model::default();
        let w = m.create_workspace("a").unwrap();
        let dest = m.create_workspace("b").unwrap();
        let (t0, _) = m.create_tab(&w, "t0", "s0").unwrap();
        let (_t1, _) = m.create_tab(&w, "t1", "s1").unwrap();
        let (t2, _) = m.create_tab(&w, "t2", "s2").unwrap();
        let i = m.workspaces.iter().position(|x| x.id == w).unwrap();
        m.workspaces[i].active_tab = m.workspaces[i]
            .tabs
            .iter()
            .position(|t| t.id == t2)
            .unwrap();
        m.move_tab(&t0, &dest).unwrap();
        let i = m.workspaces.iter().position(|x| x.id == w).unwrap();
        assert_eq!(m.workspaces[i].tabs[m.workspaces[i].active_tab].id, t2);
    }

    #[test]
    fn directional_wrap_selects_opposite_edge_and_cycle_can_stop() {
        let (mut m, _, _, p1) = model();
        let p2 = m.split(&p1, Dir::Right, 0.5, "s2").unwrap();
        let p3 = m.split(&p2, Dir::Right, 0.5, "s3").unwrap();
        assert_eq!(m.focus_directional(&p3, "right", true).unwrap(), p1);
        assert_eq!(m.cycle_focus(&p3, 1, true).unwrap(), p1);
        assert!(matches!(
            m.cycle_focus(&p3, 1, false),
            Err(LayoutError::Invalid(_))
        ));
    }
}
