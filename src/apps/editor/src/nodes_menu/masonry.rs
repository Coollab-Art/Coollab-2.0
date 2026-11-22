//! Where group boxes of one width go: each, in order, at the bottom of the
//! column whose bottom is highest, so expanding a box pushes down only its
//! own column and the boxes after it.

/// Where a box goes: its column, and its top within it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub column: usize,
    pub top: f32,
}

/// Where each box of `heights` goes in `columns` columns, `gap` apart, and
/// the height of the tallest column. A tie goes to the leftmost column.
pub fn masonry(heights: &[f32], columns: usize, gap: f32) -> (Vec<Placed>, f32) {
    let mut bottoms = vec![0.0_f32; columns.max(1)];
    let placed = (heights.iter())
        .map(|height| {
            let (column, top) = (bottoms.iter().copied().enumerate()).fold(
                (0, f32::INFINITY),
                |best, (column, bottom)| match bottom < best.1 {
                    true => (column, bottom),
                    false => best,
                },
            );
            bottoms[column] = top + height + gap;
            Placed { column, top }
        })
        .collect();
    let tallest = bottoms.iter().copied().fold(0.0, f32::max);
    (placed, (tallest - gap).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_box_goes_in_the_highest_column() {
        let (placed, height) = masonry(&[100.0, 50.0, 30.0, 30.0], 2, 10.0);
        let columns: Vec<usize> = placed.iter().map(|placed| placed.column).collect();
        assert_eq!(columns, [0, 1, 1, 1]);
        assert_eq!(placed[2].top, 60.0);
        assert_eq!(placed[3].top, 100.0);
        assert_eq!(height, 130.0);
    }

    /// Expanding a box moves the boxes after it, never those before it.
    #[test]
    fn expanding_a_box_moves_only_the_boxes_after_it() {
        let (collapsed, _) = masonry(&[60.0, 60.0, 60.0, 60.0], 2, 0.0);
        let (expanded, _) = masonry(&[60.0, 200.0, 60.0, 60.0], 2, 0.0);
        assert_eq!(collapsed[..2], expanded[..2]);
        assert_eq!(expanded[2].column, 0);
        assert_eq!(
            expanded[3],
            Placed {
                column: 0,
                top: 120.0
            }
        );
    }
}
