use std::collections::VecDeque;

/// The values inserted last, at most `capacity` of them, by key: inserting beyond it forgets the
/// oldest. A linear scan finds a key, so keep it small.
#[derive(Clone, Debug)]
pub struct RecentCache<Key, Value> {
    entries: VecDeque<(Key, Value)>,
    capacity: usize,
}

impl<Key: PartialEq, Value> RecentCache<Key, Value> {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub fn get(&self, key: &Key) -> Option<&Value> {
        (self.entries.iter())
            .find(|(held, _)| held == key)
            .map(|(_, value)| value)
    }

    /// Keeps `value` under `key`, replacing the one there, the most recent; forgets the oldest
    /// beyond the capacity.
    pub fn insert(&mut self, key: Key, value: Value) {
        self.entries.retain(|(held, _)| *held != key);
        self.entries.push_back((key, value));
        while self.entries.len() > self.capacity {
            self.entries.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RecentCache;

    #[test]
    fn inserting_beyond_the_capacity_forgets_the_oldest() {
        let mut cache = RecentCache::new(2);
        cache.insert(1, "one");
        cache.insert(2, "two");
        // Inserted again, 1 is now the most recent: 2 is the oldest.
        cache.insert(1, "one again");
        cache.insert(3, "three");
        assert_eq!(cache.get(&1), Some(&"one again"));
        assert_eq!(cache.get(&2), None);
        assert_eq!(cache.get(&3), Some(&"three"));
    }

    #[test]
    fn a_capacity_of_zero_keeps_nothing() {
        let mut cache = RecentCache::new(0);
        cache.insert(1, "one");
        assert_eq!(cache.get(&1), None);
    }
}
