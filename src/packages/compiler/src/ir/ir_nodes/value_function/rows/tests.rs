use super::*;
use crate::test_utils::run_on_the_gpu;

fn keys_of_colours() -> RowLayout {
    let oklab = slots::DeclaredEncoding {
        space: Some(slots::DeclaredSpace::Literal(slots::ColorSpaceId::Oklab)),
        alpha: Some(slots::AlphaEncoding::Premultiplied),
        ..slots::DeclaredEncoding::default()
    };
    RowLayout::of_named(&NamedTable::KeyframeTable(ValueType::Color), &oklab).unwrap()
}

/// What `call` - an expression of the accessors of a Table input `keys` and of `x`, a `u32` - gives
/// on the GPU at each of `xs`, over the rows of a `KeyframeTable<Color>` at `positions`, in order.
fn on_the_gpu(positions: &[f32], xs: &[f32], call: &str) -> Vec<u32> {
    let layout = keys_of_colours();
    let stride: usize = (layout.members.iter())
        .map(|member| packed_type(&member.encoding).unwrap().component_count())
        .sum();
    let mut rows = vec![positions.len() as u32];
    for position in positions {
        let mut row = vec![0; stride];
        row[0] = position.to_bits();
        rows.extend(row);
    }
    let accessors = (layout.accessors("keys", "rows").unwrap().into_iter())
        .map(|(_, wgsl)| wgsl)
        .collect::<Vec<_>>()
        .join("\n");
    let xs: Vec<u32> = xs.iter().map(|x| x.to_bits()).collect();
    let body = format!(
        "    for (var index = 0u; index < arrayLength(&xs); index++) {{
        let x = bitcast<f32>(xs[index]);
        results[index] = {call};
    }}"
    );
    run_on_the_gpu(&accessors, &[("rows", &rows), ("xs", &xs)], &body, xs.len())
}

/// `segment(x)` is the last row at or before `x`: the first when every row is after it, the last
/// of several at one position, 0 for no row.
#[test]
fn segment_finds_the_last_row_at_or_before_a_value() {
    let segments = |positions: &[f32], xs: &[f32]| on_the_gpu(positions, xs, "keys_segment(x)");
    assert_eq!(
        segments(&[0.0, 0.5, 1.0], &[-1.0, 0.0, 0.25, 0.5, 0.75, 1.0, 2.0]),
        [0, 0, 0, 1, 1, 2, 2]
    );
    assert_eq!(segments(&[0.0, 0.5, 0.5, 1.0], &[0.5, 0.6]), [2, 2]);
    assert_eq!(segments(&[0.3], &[0.0, 0.3, 1.0]), [0, 0, 0]);
    assert_eq!(segments(&[], &[0.0, 1.0]), [0, 0]);
}

/// Each option of an Enum member is a constant of the number a row holds it as
/// (`slots::Interpolation::option`).
#[test]
fn the_options_of_an_enum_member_are_constants_of_their_numbers() {
    let options = slots::Interpolation::options_of(ValueType::Color);
    let call = (options.iter()).fold("0u".to_owned(), |sum, option| {
        let name = &crate::gpu_helpers::option_constants_wgsl(
            "keys",
            "i32",
            [(option.as_string.as_str(), 0)],
        )[0]
        .0;
        format!("({sum}) * 10u + u32({name})")
    });
    let expected = (options.iter()).fold(0, |sum, option| sum * 10 + option.as_int as u32);
    assert_eq!(on_the_gpu(&[0.0], &[0.0], &call), [expected]);
}
