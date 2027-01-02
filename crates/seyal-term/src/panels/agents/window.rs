//! Which rows of the Agents list are in view when they do not all fit.
//!
//! A row that is pinned (the lead of a request, or an agent that needs the person) is never
//! hidden: the list scrolls between the rows, and a pinned row that was scrolled past stays at
//! the top or the bottom edge. Only when the pinned rows alone do not fit are they shown by
//! themselves, those that need the person first.

/// What the window needs to know of one row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowInfo {
    pub height: f32,
    /// Never hidden while the list can show it.
    pub pinned: bool,
    /// Needs the person: first when even the pinned rows do not fit.
    pub urgent: bool,
}

/// The rows in view, as indexes in the order shown, and the scrolling part of them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct View {
    pub shown: Vec<usize>,
    /// The first row of the scrolling part (what `agents_first` is clamped to).
    pub first: usize,
    /// How many rows the scrolling part holds.
    pub window: usize,
    /// Rows out of view.
    pub hidden: usize,
    /// The rows that fill the list: all of them, or the pinned ones alone.
    pub entries: usize,
}

/// `room` is the height of the list, `cue` the height the "N more" line takes when something is
/// hidden. `must_show` is a row the keyboard is on.
pub(super) fn view(
    rows: &[RowInfo],
    first: usize,
    room: f32,
    cue: f32,
    must_show: Option<usize>,
) -> View {
    let n = rows.len();
    if n == 0 || rows.iter().map(|r| r.height).sum::<f32>() <= room {
        return View {
            shown: (0..n).collect(),
            first: 0,
            window: n,
            hidden: 0,
            entries: n,
        };
    }
    let avail = (room - cue).max(0.0);
    let pins: Vec<usize> = (0..n).filter(|&i| rows[i].pinned).collect();
    let pin_sum: f32 = pins.iter().map(|&i| rows[i].height).sum();
    let least = rows
        .iter()
        .filter(|r| !r.pinned)
        .map(|r| r.height)
        .fold(f32::MAX, f32::min);
    let least = if least == f32::MAX { 0.0 } else { least };
    if pin_sum + least > avail {
        return compact(rows, &pins, first, avail, must_show);
    }
    // How many rows from `first` fit with the pinned rows outside them.
    let fit = |first: usize| {
        (1..=n - first)
            .rev()
            .find(|&count| {
                let inside: f32 = rows[first..first + count].iter().map(|r| r.height).sum();
                let outside: f32 = pins
                    .iter()
                    .filter(|&&p| p < first || p >= first + count)
                    .map(|&p| rows[p].height)
                    .sum();
                inside + outside <= avail
            })
            .unwrap_or(1)
    };
    let mut first = first.min(n - 1);
    if let Some(target) = must_show.filter(|&t| t < n && !rows[t].pinned) {
        if target < first {
            first = target;
        }
        while target >= first + fit(first) && first < target {
            first += 1;
        }
    }
    while first > 0 && first + fit(first) == n && first - 1 + fit(first - 1) == n {
        first -= 1;
    }
    let count = fit(first);
    let shown: Vec<usize> = (0..n)
        .filter(|&i| (first..first + count).contains(&i) || rows[i].pinned)
        .collect();
    View {
        hidden: n - shown.len(),
        shown,
        first,
        window: count,
        entries: n,
    }
}

/// Even the pinned rows do not fit: the list is then the pinned rows, those that need the person
/// first, followed by all the others, and scrolls through them, so every row can be reached.
fn compact(
    rows: &[RowInfo],
    pins: &[usize],
    first: usize,
    avail: f32,
    must_show: Option<usize>,
) -> View {
    let mut order = pins.to_vec();
    order.sort_by_key(|&i| !rows[i].urgent);
    order.extend((0..rows.len()).filter(|&i| !rows[i].pinned));
    let len = order.len();
    let fit = |first: usize| {
        let mut used = 0.0;
        let mut count = 0;
        for &i in &order[first..] {
            if used + rows[i].height > avail && count > 0 {
                break;
            }
            used += rows[i].height;
            count += 1;
        }
        count
    };
    let mut first = first.min(len.saturating_sub(1));
    if let Some(target) = must_show.and_then(|t| order.iter().position(|&i| i == t)) {
        if target < first {
            first = target;
        }
        while target >= first + fit(first) && first < target {
            first += 1;
        }
    }
    while first > 0 && first + fit(first) == len && first - 1 + fit(first - 1) == len {
        first -= 1;
    }
    let count = fit(first);
    let shown = order[first..first + count].to_vec();
    View {
        hidden: rows.len() - shown.len(),
        shown,
        first,
        window: count,
        entries: len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(spec: &[(f32, bool, bool)]) -> Vec<RowInfo> {
        spec.iter()
            .map(|&(height, pinned, urgent)| RowInfo {
                height,
                pinned,
                urgent,
            })
            .collect()
    }

    #[test]
    fn all_rows_show_when_they_fit() {
        let r = rows(&[(44.0, true, false); 3]);
        assert_eq!(view(&r, 0, 200.0, 20.0, None).hidden, 0);
    }

    #[test]
    fn a_lead_scrolled_past_stays_at_the_top_and_one_below_stays_at_the_bottom() {
        // lead, 5 rows, lead, 5 rows, lead.
        let mut spec = vec![(44.0, false, false); 13];
        for lead in [0, 6, 12] {
            spec[lead].1 = true;
        }
        let r = rows(&spec);
        let v = view(&r, 3, 264.0, 20.0, None);
        assert!(v.shown.contains(&0) && v.shown.contains(&12));
        assert!(v.shown.contains(&6) || (v.first..v.first + v.window).contains(&6));
        assert_eq!(v.shown.first(), Some(&0));
        assert_eq!(v.shown.last(), Some(&12));
        assert!(v.hidden > 0);
    }

    #[test]
    fn an_agent_that_needs_the_person_is_never_behind_the_more_line() {
        let mut spec = vec![(44.0, false, false); 20];
        spec[0].1 = true;
        spec[17] = (44.0, true, true);
        let r = rows(&spec);
        for first in 0..20 {
            assert!(view(&r, first, 264.0, 20.0, None).shown.contains(&17));
        }
    }

    #[test]
    fn when_pinned_rows_do_not_fit_those_that_need_the_person_come_first() {
        let mut spec = vec![(44.0, true, false); 6];
        spec[4].2 = true;
        let r = rows(&spec);
        let v = view(&r, 0, 110.0, 20.0, None);
        assert_eq!(v.shown[0], 4);
        assert!(v.hidden > 0);
    }

    #[test]
    fn every_row_can_be_reached_by_scrolling_even_when_the_pinned_rows_do_not_fit() {
        let mut spec = vec![(44.0, false, false); 14];
        for lead in [0, 5, 9, 12] {
            spec[lead].1 = true;
        }
        let r = rows(&spec);
        for room in [150.0, 264.0] {
            let mut seen = std::collections::HashSet::new();
            for first in 0..14 {
                seen.extend(view(&r, first, room, 20.0, None).shown);
            }
            assert_eq!(seen.len(), 14, "room {room}");
        }
    }

    #[test]
    fn the_keyboard_row_is_brought_into_view() {
        let r = rows(&[(44.0, false, false); 20]);
        let v = view(&r, 0, 264.0, 20.0, Some(15));
        assert!(v.shown.contains(&15));
    }
}
