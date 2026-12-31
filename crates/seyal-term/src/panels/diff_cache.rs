//! What is read out of the diff text, kept until the text changes: drawing and hit testing ask
//! for it many times a frame, and a large diff is costly to read each time.

use super::changes_split::{counts, diff_lines};
use super::review::{LineNo, line_numbers};
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Files whose rows are held: the open one, the wide view's, and one being looked up.
const HELD_FILES: usize = 4;

/// One file's diff rows and their line numbers.
pub(in crate::app) type FileRows = Rc<(Vec<(DiffKind, String)>, Vec<LineNo>)>;
/// Lines added and removed, per file.
pub(in crate::app) type Counts = Rc<HashMap<String, (u32, u32)>>;

#[derive(Clone, Debug, Default)]
pub(in crate::app) struct DiffCache(RefCell<Read>);

#[derive(Clone, Debug, Default)]
struct Read {
    /// The text everything below was read from, shared with the changes so that one address
    /// means one text.
    diff: Arc<str>,
    truncated: bool,
    files: Vec<(String, FileRows)>,
    counts: Option<Counts>,
}

impl DiffCache {
    fn of(&self, diff: &Arc<str>, truncated: bool) -> std::cell::RefMut<'_, Read> {
        let mut read = self.0.borrow_mut();
        let same = Arc::ptr_eq(&read.diff, diff) || read.diff == *diff;
        if read.truncated != truncated || !same {
            *read = Read {
                diff: diff.clone(),
                truncated,
                ..Read::default()
            };
        } else if !Arc::ptr_eq(&read.diff, diff) {
            read.diff = diff.clone();
        }
        read
    }

    pub(in crate::app) fn rows(&self, diff: &Arc<str>, truncated: bool, path: &str) -> FileRows {
        let mut read = self.of(diff, truncated);
        if let Some((_, rows)) = read.files.iter().find(|(held, _)| held == path) {
            return rows.clone();
        }
        let lines = diff_lines(diff, path);
        let nos = line_numbers(&lines);
        let rows = Rc::new((lines, nos));
        if read.files.len() >= HELD_FILES {
            read.files.remove(0);
        }
        read.files.push((path.to_owned(), rows.clone()));
        rows
    }

    pub(in crate::app) fn counts(&self, diff: &Arc<str>, truncated: bool) -> Counts {
        let mut read = self.of(diff, truncated);
        read.counts
            .get_or_insert_with(|| {
                let counted = counts(diff, truncated).into_iter();
                Rc::new(counted.map(|(path, n)| (path.to_owned(), n)).collect())
            })
            .clone()
    }
}

impl PanelsState {
    /// The diff rows of the file `path`, read once per diff.
    pub(in crate::app) fn file_rows(&self, path: &str) -> FileRows {
        self.diff_cache
            .rows(&self.changes.diff, self.changes.truncated, path)
    }

    pub(in crate::app) fn line_counts(&self) -> Counts {
        self.diff_cache
            .counts(&self.changes.diff, self.changes.truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_diff_is_read_again_and_the_same_one_is_not() {
        let diff = |word: &str| -> Arc<str> {
            format!("diff --git a/a b/a\n@@ -0,0 +1 @@\n+{word}\n").into()
        };
        let cache = DiffCache::default();
        let first = diff("one");
        let held = cache.rows(&first, false, "a");
        assert!(Rc::ptr_eq(&held, &cache.rows(&first, false, "a")));
        assert!(Rc::ptr_eq(&held, &cache.rows(&diff("one"), false, "a")));
        assert_eq!(cache.counts(&first, false).get("a"), Some(&(1, 0)));
        assert_eq!(cache.counts(&first, true).get("a"), None, "cut short");
        assert_eq!(cache.rows(&diff("two"), false, "a").0[1].1, "+two");
    }
}
