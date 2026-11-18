// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Bounded recent-value set.
//!
//! Several live WAM paths need to remember that they already saw a fact or a
//! persisted assessment. Keeping every id for the whole run makes memory grow
//! with the event count: a 10M mixed run reached 3.0GB peak RSS and the set
//! would keep growing for a 24h run.
//!
//! [`RecentSet`] keeps only the most recent `capacity` values. Callers must
//! provide a second, monotone guard when they need exact idempotency beyond
//! this window; the WAM kernel does that with its capture-order watermark.
//! Persistence callers can re-write an old key safely because the tables use
//! `INSERT OR IGNORE` / primary-key upserts.

use std::collections::{HashSet, VecDeque};
use std::hash::Hash;
use std::sync::Arc;

/// A set that forgets its oldest value once `capacity` is exceeded.
#[derive(Debug, Clone)]
pub struct RecentSet<T> {
    values: HashSet<Arc<T>>,
    order: VecDeque<Arc<T>>,
    capacity: usize,
}

impl<T> RecentSet<T>
where
    T: Eq + Hash,
{
    /// `capacity` is clamped to at least one entry so the set always retains
    /// the most recent value it was given.
    pub fn new(capacity: usize) -> Self {
        Self {
            values: HashSet::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// Returns true when `value` was not already retained. When the set is
    /// full, the oldest value is forgotten before returning.
    pub fn insert(&mut self, value: T) -> bool {
        if self.values.contains(&value) {
            return false;
        }
        let value = Arc::new(value);
        self.values.insert(Arc::clone(&value));
        self.order.push_back(value);
        while self.order.len() > self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.values.remove(&oldest);
            }
        }
        true
    }

    pub fn contains(&self, value: &T) -> bool {
        self.values.contains(value)
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn clear(&mut self) {
        self.values.clear();
        self.order.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_is_rejected_without_growing() {
        let mut set = RecentSet::new(8);
        assert!(set.insert("a".to_string()));
        assert!(!set.insert("a".to_string()));
        assert_eq!(set.len(), 1);
        assert!(set.contains(&"a".to_string()));
    }

    #[test]
    fn oldest_value_is_forgotten_at_capacity() {
        let mut set = RecentSet::new(2);
        assert!(set.insert("a".to_string()));
        assert!(set.insert("b".to_string()));
        assert!(set.insert("c".to_string()));
        assert_eq!(set.len(), 2);
        assert!(!set.contains(&"a".to_string()));
        assert!(set.contains(&"b".to_string()));
        assert!(set.contains(&"c".to_string()));
    }

    #[test]
    fn reinserted_value_is_retained_again() {
        let mut set = RecentSet::new(2);
        assert!(set.insert("a".to_string()));
        assert!(set.insert("b".to_string()));
        assert!(set.insert("c".to_string()));
        assert!(set.insert("a".to_string()));
        assert!(set.contains(&"a".to_string()));
        assert!(!set.contains(&"b".to_string()));
    }

    #[test]
    fn clear_forgets_everything_and_keeps_capacity() {
        let mut set = RecentSet::new(2);
        assert!(set.insert("a".to_string()));
        set.clear();
        assert!(set.is_empty());
        assert!(set.insert("b".to_string()));
        assert!(set.insert("c".to_string()));
        assert!(!set.insert("b".to_string()));
    }

    #[test]
    fn zero_capacity_still_retains_the_latest_value() {
        let mut set = RecentSet::new(0);
        assert!(set.insert("a".to_string()));
        assert_eq!(set.len(), 1);
        assert!(!set.insert("a".to_string()));
        assert!(set.insert("b".to_string()));
        assert!(!set.contains(&"a".to_string()));
    }
}
