//! Rows of different heights in a box that scrolls by whole rows: where each sits, which show,
//! and how far to scroll to show one. Built once per use, in time linear in the rows.

#[derive(Debug, Default)]
pub(in crate::app) struct Strip {
    /// `tops[i]` is where row `i` starts; the last entry is where the rows end.
    tops: Vec<f32>,
}

impl Strip {
    pub(in crate::app) fn new(heights: impl IntoIterator<Item = f32>) -> Self {
        let mut tops = vec![0.0];
        for h in heights {
            tops.push(tops.last().copied().unwrap_or(0.0) + h);
        }
        Self { tops }
    }

    pub(in crate::app) fn len(&self) -> usize {
        self.tops.len() - 1
    }

    pub(in crate::app) fn height(&self, i: usize) -> f32 {
        self.tops[i + 1] - self.tops[i]
    }

    /// How far below row `first` row `i` starts.
    pub(in crate::app) fn offset(&self, first: usize, i: usize) -> f32 {
        self.tops[i] - self.tops[first]
    }

    /// The furthest the box scrolls: the first row from which the rest fits.
    pub(in crate::app) fn most(&self, view: f32) -> usize {
        let end = self.tops[self.len()];
        self.tops
            .partition_point(|&top| end - top > view)
            .min(self.len().saturating_sub(1))
    }

    /// The scroll kept inside what there is.
    pub(in crate::app) fn first(&self, first: usize, view: f32) -> usize {
        first.min(self.most(view))
    }

    /// The rows from `first` on that fit whole; at least one, so a row taller than the box
    /// still shows.
    pub(in crate::app) fn visible(&self, first: usize, view: f32) -> std::ops::Range<usize> {
        if first >= self.len() {
            return first..first;
        }
        let limit = self.tops[first] + view + 0.01;
        let end = self.tops.partition_point(|&top| top <= limit) - 1;
        first..end.max(first + 1).min(self.len())
    }

    /// The visible row `y` below the box's top is on.
    pub(in crate::app) fn at(&self, first: usize, view: f32, y: f32) -> Option<usize> {
        if y < 0.0 {
            return None;
        }
        self.visible(first, view)
            .find(|&i| y < self.offset(first, i) + self.height(i))
    }

    /// The scroll that shows row `i`, moved from `first` no further than it has to.
    pub(in crate::app) fn show(&self, first: usize, i: usize, view: f32) -> usize {
        let i = i.min(self.len().saturating_sub(1));
        let mut first = first.min(i);
        while first < i && self.offset(first, i) + self.height(i) > view + 0.01 {
            first += 1;
        }
        self.first(first, view).min(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolls_rows_of_different_heights() {
        let strip = Strip::new([18.0, 18.0, 90.0, 18.0, 18.0]);
        assert_eq!(strip.visible(0, 60.0), 0..2);
        assert_eq!(strip.visible(2, 60.0), 2..3, "too tall still shows");
        assert_eq!(strip.most(60.0), 3);
        assert_eq!(strip.show(0, 4, 60.0), 3);
        assert_eq!(strip.show(3, 0, 60.0), 0);
        assert_eq!(strip.at(0, 60.0, 20.0), Some(1));
        assert_eq!(strip.at(0, 60.0, 50.0), None);
        assert_eq!(Strip::new([]).visible(0, 60.0), 0..0);
    }
}
