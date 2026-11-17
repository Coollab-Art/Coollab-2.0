use std::collections::HashSet;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_repeated_item_is_found() {
        assert_eq!(first_duplicate(["a", "b", "c", "b", "a"]), Some("b"));
        assert_eq!(first_duplicate(["a", "b"]), None);
        assert_eq!(first_duplicate(Vec::<u8>::new()), None);
    }
}
