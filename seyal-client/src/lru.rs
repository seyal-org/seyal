//! A byte-bounded least-recently-used map: entries carry a cost, the total stays under a cap.

use std::{collections::HashMap, hash::Hash};

pub struct SizedLru<K, V> {
    cap: usize,
    used: usize,
    tick: u64,
    map: HashMap<K, Entry<V>>,
}

struct Entry<V> {
    value: V,
    cost: usize,
    used_at: u64,
}

impl<K: Hash + Eq + Clone, V> SizedLru<K, V> {
    pub fn new(cap: usize) -> Self {
        SizedLru {
            cap,
            used: 0,
            tick: 0,
            map: HashMap::new(),
        }
    }

    /// Stores `value` at `cost` bytes, evicting the least recently used until it fits. An entry
    /// larger than the whole cap is refused (false) and evicts nothing.
    pub fn insert(&mut self, key: K, value: V, cost: usize) -> bool {
        if cost > self.cap {
            return false;
        }
        self.remove(&key);
        while self.used + cost > self.cap {
            let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, e)| e.used_at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
        self.tick += 1;
        self.used += cost;
        self.map.insert(
            key,
            Entry {
                value,
                cost,
                used_at: self.tick,
            },
        );
        true
    }

    /// The value, now the most recently used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(key).map(|e| {
            e.used_at = tick;
            &e.value
        })
    }

    pub fn contains(&self, key: &K) -> bool {
        self.map.contains_key(key)
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let e = self.map.remove(key)?;
        self.used -= e.cost;
        Some(e.value)
    }

    /// Drops every entry the predicate rejects.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        let used = &mut self.used;
        self.map.retain(|k, e| {
            let k = keep(k);
            if !k {
                *used -= e.cost;
            }
            k
        });
    }

    pub fn used(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_and_ignores_oversized() {
        let mut c = SizedLru::new(10);
        assert!(c.insert("a", 1, 4));
        assert!(c.insert("b", 2, 4));
        assert_eq!(c.get(&"a"), Some(&1)); // a is now newer than b
        assert!(c.insert("c", 3, 4)); // evicts b
        assert!(c.contains(&"a") && c.contains(&"c") && !c.contains(&"b"));
        assert_eq!(c.used(), 8);
        assert!(!c.insert("big", 9, 11));
        assert_eq!(c.len(), 2, "an oversized entry evicts nothing");
        assert!(c.insert("a", 5, 6)); // replacing re-accounts
        assert_eq!(c.used(), 10);
        c.retain(|k| *k != "a");
        assert_eq!((c.used(), c.len()), (4, 1));
    }
}
