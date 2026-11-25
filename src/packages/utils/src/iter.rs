use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// The first item `items` yields a second time, for a check that names it.
pub fn first_duplicate<T: Eq + Hash>(items: impl IntoIterator<Item = T>) -> Option<T> {
    let mut seen = HashSet::new();
    for item in items {
        if seen.contains(&item) {
            return Some(item);
        }
        seen.insert(item);
    }
    None
}

/// `items`, keeping only the first of each key `key_of` gives, in order.
pub fn first_per_key<T, K: Eq + Hash>(
    items: impl IntoIterator<Item = T>,
    key_of: impl Fn(&T) -> K,
) -> Vec<T> {
    let mut seen = HashSet::new();
    (items.into_iter())
        .filter(|item| seen.insert(key_of(item)))
        .collect()
}

/// Each of `starts` and every item it reaches through `producers_of`, each
/// after the items it reaches: a post-order walk, each item once. A cycle is
/// cut where the walk first meets it, the item met again returned beside the
/// order.
pub fn producers_first<T: Copy + Eq + Hash>(
    starts: impl IntoIterator<Item = T>,
    producers_of: impl Fn(T) -> Vec<T>,
) -> (Vec<T>, Option<T>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        InProgress,
        Done,
    }

    struct Walk<T, F> {
        producers_of: F,
        marks: HashMap<T, Mark>,
        order: Vec<T>,
        cycle_at: Option<T>,
    }

    impl<T: Copy + Eq + Hash, F: Fn(T) -> Vec<T>> Walk<T, F> {
        fn visit(&mut self, item: T) {
            match self.marks.get(&item) {
                Some(Mark::Done) => return,
                Some(Mark::InProgress) => {
                    self.cycle_at.get_or_insert(item);
                    return;
                }
                None => {}
            }
            self.marks.insert(item, Mark::InProgress);
            for producer in (self.producers_of)(item) {
                self.visit(producer);
            }
            self.marks.insert(item, Mark::Done);
            self.order.push(item);
        }
    }

    let mut walk = Walk {
        producers_of,
        marks: HashMap::new(),
        order: Vec::new(),
        cycle_at: None,
    };
    for start in starts {
        walk.visit(start);
    }
    (walk.order, walk.cycle_at)
}

/// The shortest chain from `from` to `to`, each item one of
/// `successors_of` the one before, both included - `[a, .., a]` for a
/// cycle through `a` - found breadth first; `None` when `from` reaches no
/// `to`.
pub fn shortest_path<T: Copy + Eq + Hash>(
    from: T,
    to: T,
    successors_of: impl Fn(T) -> Vec<T>,
) -> Option<Vec<T>> {
    let mut reached_from: HashMap<T, T> = HashMap::new();
    let mut frontier = vec![from];
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for item in frontier {
            for successor in successors_of(item) {
                if reached_from.contains_key(&successor) {
                    continue;
                }
                reached_from.insert(successor, item);
                if successor == to {
                    // Back from `to`, each item's to the one it was reached
                    // from, until `from`, which a cycle reaches again.
                    let mut path = vec![to];
                    let mut at = to;
                    while let Some(&before) = reached_from.get(&at) {
                        path.push(before);
                        if before == from {
                            break;
                        }
                        at = before;
                    }
                    path.reverse();
                    return Some(path);
                }
                next.push(successor);
            }
        }
        frontier = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3 reads 1 and 2, which read 0.
    fn producers(item: u8) -> Vec<u8> {
        match item {
            3 => vec![1, 2],
            1 | 2 => vec![0],
            _ => vec![],
        }
    }

    #[test]
    fn each_item_comes_after_its_producers_once() {
        assert_eq!(producers_first([3], producers), (vec![0, 1, 2, 3], None));
        let (order, cycle_at) = producers_first([2, 3], producers);
        assert_eq!(order, [0, 2, 1, 3]);
        assert_eq!(cycle_at, None);
    }

    #[test]
    fn a_cycle_is_cut_and_named() {
        let looping = |item: u8| match item {
            0 => vec![1],
            _ => vec![0],
        };
        let (order, cycle_at) = producers_first([0], looping);
        assert_eq!(order, [1, 0]);
        assert_eq!(cycle_at, Some(0));
    }

    /// The shortest of two chains is named, a cycle back to its start too,
    /// and an item reached by none is not.
    #[test]
    fn the_shortest_path_is_found() {
        // 0 reaches 3 through 1 and 2, or directly through 4.
        let next = |item: u8| match item {
            0 => vec![1, 4],
            1 => vec![2],
            2 | 4 => vec![3],
            3 => vec![0],
            _ => vec![],
        };
        assert_eq!(shortest_path(0, 3, next), Some(vec![0, 4, 3]));
        assert_eq!(shortest_path(0, 0, next), Some(vec![0, 4, 3, 0]));
        assert_eq!(shortest_path(0, 5, next), None);
        assert_eq!(shortest_path(5, 5, next), None);
    }

    #[test]
    fn the_first_repeated_item_is_found() {
        assert_eq!(first_duplicate(["a", "b", "c", "b", "a"]), Some("b"));
        assert_eq!(first_duplicate(["a", "b"]), None);
        assert_eq!(first_duplicate(Vec::<u8>::new()), None);
    }
}
