//! The split tree: pure geometry and structure of one tab.

use super::*;

impl Node {
    pub(super) fn append(root: &mut Option<Node>, pane: String) -> R<()> {
        Self::append_branch(root, Node::Pane { pane })
    }

    pub(super) fn append_branch(root: &mut Option<Node>, branch: Node) -> R<()> {
        if let Some(root) = root.as_ref() {
            Self::check_split_depth(root.max_depth().max(branch.max_depth()))?;
        }
        *root = Some(match root.take() {
            Some(root) => Node::Split {
                dir: Dir::Right,
                ratio: 0.5,
                a: Box::new(root),
                b: Box::new(branch),
            },
            None => branch,
        });
        Ok(())
    }

    fn max_depth(&self) -> usize {
        match self {
            Self::Pane { .. } => 0,
            Self::Split { a, b, .. } => 1 + a.max_depth().max(b.max_depth()),
        }
    }

    /// Adding a level at this depth must leave room for the layout's JSON envelope.
    pub(super) fn check_split_depth(depth: usize) -> R<()> {
        if depth >= MAX_SPLIT_DEPTH {
            Err(LayoutError::Invalid(format!(
                "split would nest deeper than {MAX_SPLIT_DEPTH} levels"
            )))
        } else {
            Ok(())
        }
    }

    /// The master-stack tree of `panes`: the first one with `ratio` of the space, the others in
    /// equal shares beside it (`dir` right) or below it (`dir` down).
    pub(super) fn master_stack(panes: &[String], dir: Dir, ratio: f32) -> Option<Node> {
        // Halved, not chained, so that many panes stay a shallow tree.
        fn stack(panes: &[String], dir: Dir) -> Option<Node> {
            let half = panes.len().div_ceil(2);
            match panes {
                [] => None,
                [pane] => Some(Node::Pane { pane: pane.clone() }),
                _ => Some(Node::Split {
                    dir,
                    ratio: half as f32 / panes.len() as f32,
                    a: Box::new(stack(&panes[..half], dir)?),
                    b: Box::new(stack(&panes[half..], dir)?),
                }),
            }
        }
        let (master, rest) = panes.split_first()?;
        let master = Node::Pane {
            pane: master.clone(),
        };
        let across = if dir == Dir::Right {
            Dir::Down
        } else {
            Dir::Right
        };
        Some(match stack(rest, across) {
            None => master,
            Some(b) => Node::Split {
                dir,
                ratio,
                a: Box::new(master),
                b: Box::new(b),
            },
        })
    }

    pub(crate) fn equalize_area(&mut self) -> usize {
        match self {
            Node::Pane { .. } => 1,
            Node::Split { a, b, ratio, .. } => {
                let left = a.equalize_area();
                let total = left + b.equalize_area();
                *ratio = left as f32 / total as f32;
                total
            }
        }
    }

    pub(crate) fn retained(&self, keep: &std::collections::HashSet<String>) -> Option<Node> {
        match self {
            Node::Pane { pane } => keep.contains(pane).then(|| self.clone()),
            Node::Split { dir, ratio, a, b } => match (a.retained(keep), b.retained(keep)) {
                (None, None) => None,
                (Some(node), None) | (None, Some(node)) => Some(node),
                (Some(a), Some(b)) => Some(Node::Split {
                    dir: *dir,
                    ratio: *ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                }),
            },
        }
    }
    pub fn panes(&self, out: &mut Vec<String>) {
        match self {
            Node::Pane { pane } => out.push(pane.clone()),
            Node::Split { a, b, .. } => {
                a.panes(out);
                b.panes(out);
            }
        }
    }

    pub(super) fn split(&mut self, target: &str, dir: Dir, new: &str, ratio: f32) -> bool {
        match self {
            Node::Pane { pane } if pane == target => {
                let old = Node::Pane { pane: pane.clone() };
                *self = Node::Split {
                    dir,
                    ratio,
                    a: Box::new(old),
                    b: Box::new(Node::Pane { pane: new.into() }),
                };
                true
            }
            Node::Pane { .. } => false,
            Node::Split { a, b, .. } => {
                a.split(target, dir, new, ratio) || b.split(target, dir, new, ratio)
            }
        }
    }

    /// Depth of a pane below this node (0 at the node itself).
    pub(super) fn depth_of(&self, target: &str) -> Option<usize> {
        match self {
            Node::Pane { pane } => (pane == target).then_some(0),
            Node::Split { a, b, .. } => a
                .depth_of(target)
                .or_else(|| b.depth_of(target))
                .map(|d| d + 1),
        }
    }

    /// Swaps the children of the split whose second child is `new`.
    pub(crate) fn swap_new_first(&mut self, new: &str) -> bool {
        if let Node::Split { a, b, .. } = self {
            if matches!(&**b, Node::Pane { pane } if pane == new) {
                std::mem::swap(a, b);
                return true;
            }
            return a.swap_new_first(new) || b.swap_new_first(new);
        }
        false
    }

    pub(super) fn insert_branch(&mut self, target: &str, branch: &Node, edge: &str) -> R<()> {
        let (dir, before) = match edge {
            "left" => (Dir::Right, true),
            "right" => (Dir::Right, false),
            "top" => (Dir::Down, true),
            "bottom" => (Dir::Down, false),
            _ => {
                return Err(LayoutError::Invalid(
                    "edge must be left, right, top or bottom".into(),
                ));
            }
        };
        let depth = self
            .depth_of(target)
            .ok_or_else(|| LayoutError::NotFound(format!("no target pane {target}")))?;
        Self::check_split_depth(depth + branch.max_depth())?;
        self.insert_edge(target, branch, dir, before);
        Ok(())
    }

    fn insert_edge(&mut self, target: &str, branch: &Node, dir: Dir, before: bool) -> bool {
        match self {
            Node::Pane { pane: current } if current == target => {
                let existing = self.clone();
                let inserted = branch.clone();
                let (a, b) = if before {
                    (inserted, existing)
                } else {
                    (existing, inserted)
                };
                *self = Node::Split {
                    dir,
                    ratio: 0.5,
                    a: Box::new(a),
                    b: Box::new(b),
                };
                true
            }
            Node::Pane { .. } => false,
            Node::Split { a, b, .. } => {
                a.insert_edge(target, branch, dir, before)
                    || b.insert_edge(target, branch, dir, before)
            }
        }
    }

    /// Removes a pane; the sibling takes its place. Returns None when the node was the pane itself.
    pub(super) fn remove(self, target: &str) -> Option<Node> {
        match self {
            Node::Pane { pane } if pane == target => None,
            n @ Node::Pane { .. } => Some(n),
            Node::Split { dir, ratio, a, b } => match (a.remove(target), b.remove(target)) {
                (Some(a), Some(b)) => Some(Node::Split {
                    dir,
                    ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                }),
                (Some(n), None) | (None, Some(n)) => Some(n),
                (None, None) => None,
            },
        }
    }

    /// Normalized rectangles (x, y, w, h in 0..1) for each tiled pane.
    pub fn rects(&self, x: f32, y: f32, w: f32, h: f32, out: &mut Vec<(String, [f32; 4])>) {
        match self {
            Node::Pane { pane } => out.push((pane.clone(), [x, y, w, h])),
            Node::Split {
                dir: Dir::Right,
                ratio,
                a,
                b,
            } => {
                a.rects(x, y, w * ratio, h, out);
                b.rects(x + w * ratio, y, w * (1.0 - ratio), h, out);
            }
            Node::Split {
                dir: Dir::Down,
                ratio,
                a,
                b,
            } => {
                a.rects(x, y, w, h * ratio, out);
                b.rects(x, y + h * ratio, w, h * (1.0 - ratio), out);
            }
        }
    }

    pub(super) fn rects_gap(
        &self,
        rect: [f32; 4],
        gap: [f32; 2],
        min_size: [f32; 2],
        out: &mut Vec<(String, [f32; 4])>,
    ) {
        match self {
            Node::Pane { pane } => out.push((pane.clone(), rect)),
            Node::Split {
                dir: Dir::Right,
                ratio,
                a,
                b,
            } => {
                let [x, y, w, h] = rect;
                let [gx, _] = gap;
                let split = w * ratio;
                let max_gap = (2. * (split.min(w - split) - min_size[0])).max(0.);
                let actual_gap = gx.min(max_gap);
                let aw = split - actual_gap / 2.;
                let bw = w - split - actual_gap / 2.;
                a.rects_gap([x, y, aw, h], gap, min_size, out);
                b.rects_gap([x + split + actual_gap / 2., y, bw, h], gap, min_size, out)
            }
            Node::Split {
                dir: Dir::Down,
                ratio,
                a,
                b,
            } => {
                let [x, y, w, h] = rect;
                let [_, gy] = gap;
                let split = h * ratio;
                let max_gap = (2. * (split.min(h - split) - min_size[1])).max(0.);
                let actual_gap = gy.min(max_gap);
                let ah = split - actual_gap / 2.;
                let bh = h - split - actual_gap / 2.;
                a.rects_gap([x, y, w, ah], gap, min_size, out);
                b.rects_gap([x, y + split + actual_gap / 2., w, bh], gap, min_size, out)
            }
        }
    }
}

/// The split a scheme picks for a new pane: the axis and whether the new pane goes first.
/// `panes` is the tiled count before the split, `depth` the target's depth in the tree, `rect`
/// the target's share of the tab and `grid` the tab size in cells. A cell is about twice as tall
/// as wide, which the physical aspect accounts for.
pub(super) fn choose_insertion(
    scheme: InsertScheme,
    panes: usize,
    depth: usize,
    rect: [f32; 4],
    grid: Option<(u16, u16)>,
) -> (Dir, bool) {
    let (cols, rows) = grid.unwrap_or((120, 40));
    let width = rect[2] * f32::from(cols.max(1));
    let height = rect[3] * f32::from(rows.max(1)) * 2.0;
    match scheme {
        // Axis alternates with the depth of the pane being split (dwindle).
        InsertScheme::Alternating => (
            if depth.is_multiple_of(2) {
                Dir::Right
            } else {
                Dir::Down
            },
            false,
        ),
        // Right, down, then the same two with the new pane first: each pane circles the last.
        InsertScheme::Spiral => match panes.saturating_sub(1) % 4 {
            0 => (Dir::Right, false),
            1 => (Dir::Down, false),
            2 => (Dir::Right, true),
            _ => (Dir::Down, true),
        },
        InsertScheme::LongestSide => (
            if width >= height {
                Dir::Right
            } else {
                Dir::Down
            },
            false,
        ),
        // Keep the two halves close to a 16:10 shape, whichever axis gets there.
        InsertScheme::AspectSensitive => {
            let target = 1.6_f32.ln();
            let side = ((width / 2.0) / height).ln();
            let stacked = (width / (height / 2.0)).ln();
            let dir = if (side - target).abs() <= (stacked - target).abs() {
                Dir::Right
            } else {
                Dir::Down
            };
            (dir, false)
        }
    }
}
