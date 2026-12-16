//! Fractional orders: what lists things two people may reorder at once, each holding an `f64`,
//! the list sorted by it. Moving one gives it an order between its new neighbours', so another
//! person moving another meanwhile keeps theirs.

/// `items` by increasing order, then by key on a tie, as two people placing one at the same order
/// at once make: `order_and_key` gives each its order and its key.
pub fn sorted_by_order<T, K: Ord>(
    items: impl IntoIterator<Item = T>,
    order_and_key: impl Fn(&T) -> (f64, K),
) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort_by(|a, b| {
        let ((a_order, a_key), (b_order, b_key)) = (order_and_key(a), order_and_key(b));
        a_order.total_cmp(&b_order).then(a_key.cmp(&b_key))
    });
    items
}

/// The order of one put after all of `orders`: past the last by 1, 0 at least.
pub fn order_after_last(orders: impl IntoIterator<Item = f64>) -> f64 {
    (orders.into_iter())
        .map(|order| order + 1.0)
        .fold(0.0, f64::max)
}

/// The order putting one at the place `to` among `others`, the orders of the rest in their order:
/// between those of its new neighbours, or past the end one. `None` past the place after the
/// last.
pub fn order_at_place(others: &[f64], to: usize) -> Option<f64> {
    if to > others.len() {
        return None;
    }
    let before = to.checked_sub(1).and_then(|before| others.get(before));
    Some(match (before, others.get(to)) {
        (None, None) => 0.0,
        (None, Some(after)) => after - 1.0,
        (Some(before), None) => before + 1.0,
        (Some(before), Some(after)) => (before + after) / 2.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tie_of_orders_is_broken_by_key() {
        let sorted = sorted_by_order([("b", 1.0), ("a", 1.0), ("c", -2.0)], |(key, order)| {
            (*order, *key)
        });
        assert_eq!(sorted, [("c", -2.0), ("a", 1.0), ("b", 1.0)]);
    }

    #[test]
    fn after_the_last_is_past_the_greatest_and_never_below_0() {
        assert_eq!(order_after_last([]), 0.0);
        assert_eq!(order_after_last([-5.0]), 0.0);
        assert_eq!(order_after_last([2.5, 0.5]), 3.5);
    }

    #[test]
    fn a_place_falls_between_its_neighbours() {
        let others = [0.0, 1.0];
        assert_eq!(order_at_place(&[], 0), Some(0.0));
        assert_eq!(order_at_place(&others, 0), Some(-1.0));
        assert_eq!(order_at_place(&others, 1), Some(0.5));
        assert_eq!(order_at_place(&others, 2), Some(2.0));
        assert_eq!(order_at_place(&others, 3), None);
    }
}
