//! A node a screen reader presses is bound to what it stands for, not to where it is listed.
//! Each target, and each of its buttons, gets an id once; an id is never used again, and one
//! whose target is gone, or no longer offers that button, does nothing.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

/// Ids from here on stand for targets; the surfaces' own ids are far below.
pub(super) const BOUND: u64 = 1 << 48;
/// The most targets remembered; the oldest is forgotten, and its id then does nothing.
const MOST: usize = 4096;

/// A node's id by place, and the words that say which target it is.
pub(super) type Keys = Vec<(u64, String)>;

#[derive(Default)]
pub(in crate::app) struct Book(RefCell<Inner>);

#[derive(Default)]
struct Inner {
    given: u64,
    ids: HashMap<String, u64>,
    /// The keys of `ids`, oldest first.
    order: VecDeque<String>,
}

impl Book {
    fn id(&self, key: &str) -> u64 {
        let mut book = self.0.borrow_mut();
        if let Some(id) = book.ids.get(key) {
            return *id;
        }
        let id = BOUND + book.given;
        book.given += 1;
        if book.order.len() >= MOST
            && let Some(oldest) = book.order.pop_front()
        {
            book.ids.remove(&oldest);
        }
        book.order.push_back(key.to_owned());
        book.ids.insert(key.to_owned(), id);
        id
    }

    /// Gives each row that stands for a target its own id.
    pub(super) fn bind(&self, rows: &mut [(u64, String, bool)], keys: Keys) {
        let keys = apart(keys);
        for row in rows {
            if let Some((_, key)) = keys.iter().find(|(at, _)| *at == row.0) {
                row.0 = self.id(key);
            }
        }
    }

    /// Where the node `node` is now, else `None`: its target is gone. A place that stands for a
    /// target answers only to the target's id.
    pub(super) fn place(&self, node: u64, keys: Keys) -> Option<u64> {
        let keys = apart(keys);
        if node < BOUND {
            return (!keys.iter().any(|(at, _)| *at == node)).then_some(node);
        }
        let book = self.0.borrow();
        let (key, _) = book.ids.iter().find(|(_, id)| **id == node)?;
        keys.iter().find(|(_, now)| now == key).map(|(at, _)| *at)
    }
}

/// Two lines that say the same are told apart, so no id is given twice.
fn apart(mut keys: Keys) -> Keys {
    let mut seen = HashSet::new();
    for (_, key) in &mut keys {
        while !seen.insert(key.clone()) {
            key.push('\u{1}');
        }
    }
    keys
}
