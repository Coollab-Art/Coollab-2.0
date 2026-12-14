/// One step of turning a list into another ([`list_edits`]), at the indices of the list as the
/// steps before it left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListEdit<T> {
    Remove {
        at: usize,
    },
    /// The item at `from` taken out, then put back at `to` among the others.
    Move {
        from: usize,
        to: usize,
    },
    Insert {
        at: usize,
        item: T,
    },
}

/// The steps turning `current` into `wanted`, both of distinct items: the items `wanted` lacks
/// removed, then the others moved or inserted, the longest subsequence of items in the same order
/// in both staying where it is. Moving the fewest items is what lets a list a CRDT merges keep a
/// peer's move of another item: moving one item never moves the others along.
pub fn list_edits<T: Eq + Clone>(current: &[T], wanted: &[T]) -> Vec<ListEdit<T>> {
    debug_assert!(
        are_distinct(current) && are_distinct(wanted),
        "list_edits takes lists of distinct items"
    );
    let mut edits = Vec::new();
    let mut list = current.to_vec();
    for at in (0..list.len()).rev() {
        if !wanted.contains(&list[at]) {
            list.remove(at);
            edits.push(ListEdit::Remove { at });
        }
    }
    let positions: Vec<Option<usize>> = (wanted.iter())
        .map(|item| list.iter().position(|kept| kept == item))
        .collect();
    let staying = longest_increasing_subsequence(&positions);
    for (index, item) in wanted.iter().enumerate() {
        if staying[index] {
            continue;
        }
        let from = list.iter().position(|kept| kept == item);
        if let Some(from) = from {
            list.remove(from);
        }
        // Right after the item before it, which is in place already.
        let to = (index.checked_sub(1))
            .and_then(|before| list.iter().position(|kept| *kept == wanted[before]))
            .map_or(0, |before| before + 1);
        list.insert(to, item.clone());
        edits.push(match from {
            Some(from) => ListEdit::Move { from, to },
            None => ListEdit::Insert {
                at: to,
                item: item.clone(),
            },
        });
    }
    edits
}

fn are_distinct<T: Eq>(items: &[T]) -> bool {
    (items.iter().enumerate()).all(|(index, item)| !items[..index].contains(item))
}

/// Which of `positions` make their longest increasing subsequence - not necessarily contiguous -
/// `None` taking part in none: the items already in the order they are wanted in, which stay.
fn longest_increasing_subsequence(positions: &[Option<usize>]) -> Vec<bool> {
    let mut length = vec![0_usize; positions.len()];
    let mut previous: Vec<Option<usize>> = vec![None; positions.len()];
    for (index, position) in positions.iter().enumerate() {
        let Some(position) = position else {
            continue;
        };
        length[index] = 1;
        for (before, earlier) in positions[..index].iter().enumerate() {
            if let Some(earlier) = earlier
                && earlier < position
                && length[before] + 1 > length[index]
            {
                length[index] = length[before] + 1;
                previous[index] = Some(before);
            }
        }
    }
    let mut staying = vec![false; positions.len()];
    let mut at = (0..positions.len())
        .max_by_key(|&index| length[index])
        .filter(|&index| length[index] > 0);
    while let Some(index) = at {
        staying[index] = true;
        at = previous[index];
    }
    staying
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(current: &[char], edits: &[ListEdit<char>]) -> Vec<char> {
        let mut list = current.to_vec();
        for edit in edits {
            match edit {
                ListEdit::Remove { at } => {
                    list.remove(*at);
                }
                ListEdit::Move { from, to } => {
                    let item = list.remove(*from);
                    list.insert(*to, item);
                }
                ListEdit::Insert { at, item } => list.insert(*at, *item),
            }
        }
        list
    }

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn its_edits_turn_the_current_list_into_the_wanted_one() {
        for (current, wanted) in [
            ("abcd", "dcba"),
            ("abcd", "bdxa"),
            ("", "abc"),
            ("abc", ""),
            ("abcdef", "fbxdyac"),
            ("abc", "abc"),
        ] {
            let (current, wanted) = (chars(current), chars(wanted));
            let edits = list_edits(&current, &wanted);
            assert_eq!(
                applied(&current, &edits),
                wanted,
                "{current:?} -> {wanted:?}"
            );
        }
    }

    /// The first item moved last is one move, not three of the others moved before it.
    #[test]
    fn one_item_moved_is_one_move() {
        let edits = list_edits(&chars("abcd"), &chars("bcda"));
        assert_eq!(edits, [ListEdit::Move { from: 0, to: 3 }]);
        let edits = list_edits(&chars("abcd"), &chars("adbc"));
        assert_eq!(edits, [ListEdit::Move { from: 3, to: 1 }]);
    }

    #[test]
    fn an_unchanged_list_takes_no_edit() {
        assert!(list_edits(&chars("abc"), &chars("abc")).is_empty());
    }
}
