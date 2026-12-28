//! Exact named history clears, compressed without crossing gaps between session IDs.

use std::collections::{BTreeMap, BTreeSet};

const MAX_RANGES: usize = 4096;

#[derive(Default)]
pub(super) struct Clearance(BTreeMap<u64, u64>);

impl Clearance {
    pub(super) fn contains(&self, id: u64) -> bool {
        self.0
            .range(..=id)
            .next_back()
            .is_some_and(|(_, end)| id <= *end)
    }

    /// Refuses a new disjoint range at capacity. A duplicate or a neighboring ID still fits.
    pub(super) fn insert(&mut self, id: u64) -> bool {
        let left = self
            .0
            .range(..=id)
            .next_back()
            .map(|(&start, &end)| (start, end));
        if left.is_some_and(|(_, end)| id <= end) {
            return true;
        }
        let left = left.filter(|(_, end)| end.checked_add(1) == Some(id));
        let right = id
            .checked_add(1)
            .and_then(|start| self.0.get(&start).map(|&end| (start, end)));
        if left.is_none() && right.is_none() && self.0.len() >= MAX_RANGES {
            return false;
        }
        if let Some((start, _)) = right {
            self.0.remove(&start);
        }
        self.0.insert(
            left.map_or(id, |(start, _)| start),
            right.map_or(id, |(_, end)| end),
        );
        true
    }

    pub(super) fn drop_through(&mut self, through: u64) {
        while let Some((&start, &end)) = self.0.first_key_value() {
            if start > through {
                break;
            }
            self.0.pop_first();
            if end > through {
                self.0.insert(through + 1, end);
                break;
            }
        }
    }

    /// Older successors accept at most this many IDs. Check the size before expanding.
    pub(super) fn ids(&self) -> Option<BTreeSet<u64>> {
        let count = self.0.iter().try_fold(0usize, |count, (&start, &end)| {
            let len = usize::try_from(end - start).ok()?.checked_add(1)?;
            count.checked_add(len).filter(|&n| n <= MAX_RANGES)
        });
        count.map(|_| {
            self.0
                .iter()
                .flat_map(|(&start, &end)| start..=end)
                .collect()
        })
    }

    pub(super) fn ranges(&self) -> Vec<[u64; 2]> {
        self.0.iter().map(|(&start, &end)| [start, end]).collect()
    }

    pub(super) fn from_ranges(ranges: &[[u64; 2]], through: u64) -> Option<Self> {
        if ranges.is_empty() || ranges.len() > MAX_RANGES {
            return None;
        }
        let mut previous: Option<u64> = None;
        let mut parsed = BTreeMap::new();
        for &[start, end] in ranges {
            if start <= through
                || previous.is_some_and(|last| start <= last.saturating_add(1))
                || end < start
            {
                return None;
            }
            parsed.insert(start, end);
            previous = Some(end);
        }
        Some(Self(parsed))
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}
