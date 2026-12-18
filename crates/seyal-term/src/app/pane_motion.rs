//! Where panes come from and go to when a split, close or zoom changes the pane set.
//!
//! All rects are the layout's normalised rects. The terminal grid and the PTY always use the
//! final rects at once; this only decides the start of the visual transition.

use std::collections::HashMap;

/// A pane enters from, or leaves toward, a sliver this fraction of its own size.
const SLIVER: f32 = 0.1;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PanePlan {
    /// Start rect of every pane that moves or enters (an existing pane's old rect, or the
    /// collapsed rect at the split edge for an entering one).
    pub(super) from: HashMap<String, [f32; 4]>,
    /// Closing panes: (old rect, collapsed rect at the edge facing the neighbour that grows
    /// into it).
    pub(super) closing: Vec<([f32; 4], [f32; 4])>,
}

fn centre(r: [f32; 4]) -> [f32; 2] {
    [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    w.max(0.0) * h.max(0.0)
}

/// `rect` squeezed to a sliver against its edge facing the unit direction `(dx, dy)`.
fn sliver_toward(rect: [f32; 4], dx: f32, dy: f32) -> [f32; 4] {
    let [x, y, w, h] = rect;
    if dx.abs() >= dy.abs() {
        let sw = w * SLIVER;
        [if dx >= 0.0 { x + w - sw } else { x }, y, sw, h]
    } else {
        let sh = h * SLIVER;
        [x, if dy >= 0.0 { y + h - sh } else { y }, w, sh]
    }
}

/// Plans the motion from `old` to `new` panes of one tab. `None` when nothing moves.
pub(super) fn plan(
    old: &HashMap<String, [f32; 4]>,
    new: &[(String, [f32; 4])],
) -> Option<PanePlan> {
    let mut plan = PanePlan::default();
    for (id, rect) in new {
        if let Some(&previous) = old.get(id) {
            if previous != *rect {
                plan.from.insert(id.clone(), previous);
            }
            continue;
        }
        // An entering pane grows out of the pane that was split: the surviving pane whose old
        // rect held the new one's centre. Its edge toward that pane is the split edge.
        let c = centre(*rect);
        let parent = new.iter().find(|(other, _)| {
            old.get(other).is_some_and(|o| {
                c[0] >= o[0] && c[0] <= o[0] + o[2] && c[1] >= o[1] && c[1] <= o[1] + o[3]
            })
        });
        if let Some((_, sibling)) = parent {
            let s = centre(*sibling);
            // Grow from the edge facing the sibling: collapse away from its direction.
            plan.from
                .insert(id.clone(), sliver_toward(*rect, s[0] - c[0], s[1] - c[1]));
        }
    }
    for (id, &gone) in old {
        if new.iter().any(|(other, _)| other == id) {
            continue;
        }
        let c = centre(gone);
        let neighbour = new
            .iter()
            .map(|(_, r)| (overlap(gone, *r), *r))
            .filter(|(area, _)| *area > 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, r)) = neighbour {
            let n = centre(r);
            plan.closing
                .push((gone, sliver_toward(gone, n[0] - c[0], n[1] - c[1])));
        }
    }
    (!plan.from.is_empty() || !plan.closing.is_empty()).then_some(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old(panes: &[(&str, [f32; 4])]) -> HashMap<String, [f32; 4]> {
        panes.iter().map(|(id, r)| ((*id).to_owned(), *r)).collect()
    }
    fn new(panes: &[(&str, [f32; 4])]) -> Vec<(String, [f32; 4])> {
        panes.iter().map(|(id, r)| ((*id).to_owned(), *r)).collect()
    }

    #[test]
    fn a_split_pane_enters_from_the_edge_it_shares_with_its_parent() {
        let plan = plan(
            &old(&[("a", [0.0, 0.0, 1.0, 1.0])]),
            &new(&[("a", [0.0, 0.0, 0.5, 1.0]), ("b", [0.5, 0.0, 0.5, 1.0])]),
        )
        .expect("motion");
        assert_eq!(plan.from["a"], [0.0, 0.0, 1.0, 1.0]);
        // The new right-hand pane starts as a sliver on its left edge, against "a".
        let b = plan.from["b"];
        assert_eq!((b[0], b[1], b[3]), (0.5, 0.0, 1.0));
        assert!((b[2] - 0.05).abs() < 1e-6);
        assert!(plan.closing.is_empty());
    }

    #[test]
    fn a_closed_pane_shrinks_toward_the_neighbour_that_takes_its_space() {
        let plan = plan(
            &old(&[("a", [0.0, 0.0, 0.5, 1.0]), ("b", [0.5, 0.0, 0.5, 1.0])]),
            &new(&[("a", [0.0, 0.0, 1.0, 1.0])]),
        )
        .expect("motion");
        assert_eq!(plan.from["a"], [0.0, 0.0, 0.5, 1.0]);
        let (from, to) = plan.closing[0];
        assert_eq!(from, [0.5, 0.0, 0.5, 1.0]);
        // Collapsed against its left edge, the one facing "a".
        assert_eq!((to[0], to[1], to[3]), (0.5, 0.0, 1.0));
        assert!((to[2] - 0.05).abs() < 1e-6);
    }

    #[test]
    fn a_vertical_split_enters_from_the_top_or_bottom_edge() {
        let plan = plan(
            &old(&[("a", [0.0, 0.0, 1.0, 1.0])]),
            &new(&[("a", [0.0, 0.0, 1.0, 0.5]), ("b", [0.0, 0.5, 1.0, 0.5])]),
        )
        .expect("motion");
        let b = plan.from["b"];
        assert_eq!((b[0], b[1], b[2]), (0.0, 0.5, 1.0));
        assert!((b[3] - 0.05).abs() < 1e-6);
    }

    #[test]
    fn nothing_moving_plans_nothing() {
        let same = [("a", [0.0, 0.0, 1.0, 1.0])];
        assert_eq!(plan(&old(&same), &new(&same)), None);
    }

    #[test]
    fn an_entering_pane_with_no_surviving_parent_just_appears() {
        let plan = plan(
            &old(&[("a", [0.0, 0.0, 1.0, 1.0])]),
            &new(&[("b", [0.0, 0.0, 1.0, 1.0])]),
        )
        .expect("a close is still planned");
        assert!(plan.from.is_empty());
    }
}
