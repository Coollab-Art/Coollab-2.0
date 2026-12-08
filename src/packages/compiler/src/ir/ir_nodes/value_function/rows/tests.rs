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
    let accessors = (layout.accessors("keys", "rows", None).unwrap().into_iter())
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

/// A colour member read in a space known only at runtime is packed in transit, and its accessor
/// converts it into the space named, as the conversion written for that space does.
#[test]
fn a_colour_member_is_read_in_the_space_named_at_runtime() {
    let named = slots::DeclaredEncoding {
        space: Some(slots::DeclaredSpace::Input {
            input: SlotId::new("space").unwrap(),
        }),
        alpha: Some(slots::AlphaEncoding::Premultiplied),
        ..slots::DeclaredEncoding::default()
    };
    let layout = RowLayout::of_named(&NamedTable::KeyframeTable(ValueType::Color), &named).unwrap();
    assert!(layout.reads_a_runtime_space());
    let value = (layout.members.iter())
        .find(|member| member.id.as_str() == KeyframeTable::VALUE)
        .unwrap();
    assert_eq!(value.encoding, value.read.in_transit());
    let stride: usize = (layout.members.iter())
        .map(|member| packed_type(&member.encoding).unwrap().component_count())
        .sum();
    let offset: usize = (layout.members.iter())
        .take_while(|member| member.id != value.id)
        .map(|member| packed_type(&member.encoding).unwrap().component_count())
        .sum();
    let packed = [0.6_f32, 0.08, 0.1, 0.8];
    let mut rows = vec![1; 1 + stride];
    for (component, number) in packed.iter().enumerate() {
        rows[1 + offset + component] = number.to_bits();
    }
    let accessors = (layout
        .accessors("keys", "rows", Some("chosen_space"))
        .unwrap())
    .into_iter()
    .map(|(_, wgsl)| wgsl)
    .collect::<Vec<_>>()
    .join("\n");
    let possible = value.read.possible();
    let mut declarations = format!(
        "var<private> chosen_space: u32;\n{}\n{}\n{}\n{accessors}\n",
        runtime::gpu::texel_conversion::encoding_conversion_wgsl(),
        runtime::gpu::texel_conversion::value_conversion_wgsl(),
        runtime::gpu::texel_conversion::converted_by_flags_wgsl(),
    );
    let mut body = String::new();
    for (space, to) in possible.iter().enumerate() {
        let packed_wgsl = format!(
            "vec4f({:?}, {:?}, {:?}, {:?})",
            packed[0], packed[1], packed[2], packed[3]
        );
        let expected =
            (runtime::gpu::encoding_conversion::EncodingConversion::between(&value.encoding, to)
                .unwrap())
            .wgsl(&packed_wgsl)
            .unwrap();
        declarations += &format!("fn expected_{space}() -> vec4f {{ return {expected}; }}\n");
        body += &format!("    chosen_space = {space}u;\n");
        for component in 0..4 {
            let (read, written) = (space * 8 + component, space * 8 + 4 + component);
            body += &format!("    results[{read}] = bitcast<u32>(keys_value(0u)[{component}]);\n");
            body += &format!(
                "    results[{written}] = bitcast<u32>(expected_{space}()[{component}]);\n"
            );
        }
    }
    let words = run_on_the_gpu(&declarations, &[("rows", &rows)], &body, possible.len() * 8);
    let floats: Vec<f32> = words.iter().map(|word| f32::from_bits(*word)).collect();
    for (to, both) in possible.iter().zip(floats.chunks(8)) {
        let (read, expected) = both.split_at(4);
        for (read, expected) in read.iter().zip(expected) {
            assert!(
                (read - expected).abs() < 1e-4,
                "{to:?}: {read:?}, expected {expected:?}"
            );
        }
    }
}
