/// The element of `vec`, kept sorted by `key_of`, whose key is `key`; made by
/// `make` and inserted at its position when there is none.
pub fn get_or_insert_sorted<'a, T, K: Ord + ?Sized>(
    vec: &'a mut Vec<T>,
    key: &K,
    key_of: impl Fn(&T) -> &K,
    make: impl FnOnce() -> T,
) -> &'a mut T {
    let position = match vec.binary_search_by(|element| key_of(element).cmp(key)) {
        Ok(position) => position,
        Err(position) => {
            vec.insert(position, make());
            position
        }
    };
    &mut vec[position]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_a_missing_key_at_its_position_and_finds_an_existing_one() {
        let mut vec = vec![(1, "a"), (3, "c")];
        *get_or_insert_sorted(&mut vec, &2, |(key, _)| key, || (2, "new")) = (2, "b");
        assert_eq!(vec, [(1, "a"), (2, "b"), (3, "c")]);
        get_or_insert_sorted(&mut vec, &3, |(key, _)| key, || unreachable!()).1 = "C";
        assert_eq!(vec, [(1, "a"), (2, "b"), (3, "C")]);
    }
}
