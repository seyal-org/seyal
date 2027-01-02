//! Build layouts from live pane identities, and thumbnails from the same split builder.

use super::*;
use crate::layout::{LayoutMode, Node, SavedTemplate, Tab};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Preset {
    LeadAndOneAgent,
    LeadAndAllAgents,
    SideBySide,
    MainAndStack,
    TwoByTwo,
    MainOnTop,
    ThreeColumns,
    OnePane,
}

impl Preset {
    pub(super) const ALL: [Self; 8] = [
        Self::LeadAndOneAgent,
        Self::LeadAndAllAgents,
        Self::SideBySide,
        Self::MainAndStack,
        Self::TwoByTwo,
        Self::MainOnTop,
        Self::ThreeColumns,
        Self::OnePane,
    ];

    fn slots(self, count: usize) -> usize {
        match self {
            Self::LeadAndOneAgent | Self::SideBySide => 2,
            Self::ThreeColumns => 3,
            Self::TwoByTwo | Self::MainOnTop | Self::MainAndStack => 4,
            Self::OnePane => 1,
            Self::LeadAndAllAgents => count,
        }
    }

    pub(super) fn make(
        self,
        mut panes: Vec<String>,
        lead: Option<&str>,
        focus: Option<&str>,
    ) -> Arrangement {
        let fallback = panes.first().cloned();
        let lead = lead
            .filter(|id| panes.iter().any(|pane| pane == id))
            .or(fallback.as_deref());
        let wanted = match self {
            Self::OnePane => [focus, None],
            Self::LeadAndOneAgent => [lead, focus.filter(|id| Some(*id) != lead)],
            Self::LeadAndAllAgents | Self::MainAndStack | Self::MainOnTop => [lead, None],
            _ => [None, None],
        };
        for (at, id) in wanted.into_iter().enumerate() {
            if let Some(index) = panes.iter().skip(at).position(|p| Some(p.as_str()) == id) {
                panes[at..=at + index].rotate_right(1);
            }
        }
        let slots = self.slots(panes.len()).min(panes.len());
        let overflow = panes.split_off(slots);
        let root = match self {
            Self::MainAndStack => main(&panes, Dir::Right, Dir::Down, 0.6),
            Self::MainOnTop => main(&panes, Dir::Down, Dir::Right, 0.6),
            Self::TwoByTwo if panes.len() > 2 => {
                let (top, bottom) = panes.split_at(2);
                join(
                    Dir::Down,
                    0.5,
                    equal(top, Dir::Right),
                    equal(bottom, Dir::Right),
                )
            }
            _ => equal(&panes, Dir::Right),
        };
        Arrangement {
            root,
            overflow,
            column_width: (matches!(self, Self::LeadAndAllAgents) && panes.len() > 1)
                .then_some(0.5),
        }
    }

    pub(super) fn fresh(self, source_panes: usize) -> Arrangement {
        let ids = (0..self.slots(source_panes.max(1)))
            .map(|i| format!("@{i}"))
            .collect();
        self.make(ids, Some("@0"), Some("@1"))
    }

    pub(super) fn thumbnail(self) -> Vec<[f32; 4]> {
        let arrangement = self.fresh(4);
        if arrangement.column_width.is_some() {
            // Two visible columns, with two more indicated at the clipped edge.
            return vec![
                [0.0, 0.0, 0.49, 0.44],
                [0.51, 0.0, 0.49, 0.44],
                [0.0, 0.48, 0.49, 0.44],
                [0.51, 0.48, 0.49, 0.44],
            ];
        }
        let mut rects = Vec::new();
        if let Some(root) = arrangement.root {
            root.rects(0.0, 0.0, 1.0, 1.0, &mut rects);
        }
        rects.into_iter().map(|(_, rect)| rect).collect()
    }
}

fn leaf(pane: &str) -> Node {
    Node::Pane { pane: pane.into() }
}

fn join(dir: Dir, ratio: f32, a: Option<Node>, b: Option<Node>) -> Option<Node> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Node::Split {
            dir,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        }),
        (a, b) => a.or(b),
    }
}

fn equal(panes: &[String], dir: Dir) -> Option<Node> {
    match panes {
        [] => None,
        [pane] => Some(leaf(pane)),
        _ => {
            let mid = panes.len() / 2;
            join(
                dir,
                mid as f32 / panes.len() as f32,
                equal(&panes[..mid], dir),
                equal(&panes[mid..], dir),
            )
        }
    }
}

fn main(panes: &[String], first: Dir, rest: Dir, ratio: f32) -> Option<Node> {
    let (pane, others) = panes.split_first()?;
    join(first, ratio, Some(leaf(pane)), equal(others, rest))
}

pub(super) struct Arrangement {
    pub(super) root: Option<Node>,
    pub(super) overflow: Vec<String>,
    pub(super) column_width: Option<f32>,
}

impl Arrangement {
    pub(super) fn saved(
        template: &SavedTemplate,
        mut panes: Vec<String>,
    ) -> Result<Self, ErrorBody> {
        let tree = &template.root;
        let mut slots = Vec::new();
        if let Some(tree) = tree {
            tree.panes(&mut slots);
        }
        if slots.is_empty() || slots.len() > panes.len() {
            return Err(err(
                "layout_unavailable",
                format!("Needs {} panes; this tab has {}", slots.len(), panes.len()),
            ));
        }
        let overflow = panes.split_off(slots.len());
        let root = tree
            .as_ref()
            .map(|node| {
                map_panes(node, &|slot| {
                    let index = slot.strip_prefix('@')?.parse::<usize>().ok()?;
                    panes.get(index).cloned()
                })
            })
            .transpose()?;
        if let Some(root) = &root {
            let actual = pane_ids(Some(root));
            if actual
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != panes.len()
            {
                return Err(err(
                    "invalid_state",
                    "The saved layout has duplicate pane slots",
                ));
            }
        }
        Ok(Self {
            root,
            overflow,
            column_width: template.column_width,
        })
    }

    pub(super) fn install(&self, tab: &mut Tab) {
        tab.root.clone_from(&self.root);
        tab.layout_mode = if self.column_width.is_some() {
            LayoutMode::Columns
        } else {
            LayoutMode::Bsp
        };
        tab.column_width = self.column_width.unwrap_or(0.5);
        tab.scroll_offset = 0;
        tab.previous_root = None;
        tab.zoomed = None;
        tab.zoomed_by = None;
        tab.floating = None;
        tab.split_preselect = None;
        let panes = pane_ids(tab.root.as_ref());
        tab.focus_history.retain(|id| panes.contains(id));
        if tab.focus.as_ref().is_none_or(|id| !panes.contains(id)) {
            tab.focus = panes.first().cloned();
        }
        if self.column_width.is_some() {
            // The lead is at the start. Keep the focused pane only when it fits beside it.
            if !panes
                .iter()
                .take(2)
                .any(|id| Some(id) == tab.focus.as_ref())
            {
                tab.focus = panes.first().cloned();
            }
        }
    }
}

pub(super) fn pane_ids(root: Option<&Node>) -> Vec<String> {
    let mut panes = Vec::new();
    if let Some(root) = root {
        root.panes(&mut panes);
    }
    panes
}

pub(super) fn map_panes(
    node: &Node,
    map: &impl Fn(&str) -> Option<String>,
) -> Result<Node, ErrorBody> {
    match node {
        Node::Pane { pane } => map(pane)
            .map(|pane| Node::Pane { pane })
            .ok_or_else(|| err("invalid_state", "The layout has an invalid pane slot")),
        Node::Split { dir, ratio, a, b } => Ok(Node::Split {
            dir: *dir,
            ratio: *ratio,
            a: Box::new(map_panes(a, map)?),
            b: Box::new(map_panes(b, map)?),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_lead_falls_back_before_reordering_a_focused_first_pane() {
        let arrangement = Preset::LeadAndOneAgent.make(
            vec!["p1".into(), "p2".into()],
            Some("detached"),
            Some("p1"),
        );
        assert_eq!(pane_ids(arrangement.root.as_ref()), ["p1", "p2"]);
    }
}
