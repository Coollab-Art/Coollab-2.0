use crate::operations::gpu::{EncodedField, write_encoded_bytes};
use crate::prelude::*;
use slots::Narrowing;

/// The rows of a Table's columns packed into one buffer of 32-bit words, as a shader reads a Table
/// through a single storage binding: the row count first, as a `u32`, then each row's members one
/// after the other, each column in its encoding (a colour converted from the colour value its cell
/// holds into the encoding it is packed in, an option as its number), which the shader reads back
/// with a `bitcast`: typed as packed rows (`DtyPackedRows`), so nothing reads its words as a
/// column. The rows are packed in the order they come: a reader needing them sorted sorts
/// them first. Recomputed only when a column changes - for an authored table, when its version
/// does.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPackRows {
    #[input_pins]
    pub columns: Vec<PackedColumn>,
}

/// A column of a Table, and the encoding and format it is packed in.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct PackedColumn {
    pub column: InputPin<DtyAnyBuffer>,
    pub packed: EncodedField,
}

impl Execute for OpPackRows {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let columns = (self.columns.iter())
            .map(|packed| Ok((ctx.resolve(&packed.column)?, packed.packed.clone())))
            .collect::<Result<Vec<_>>>()?;
        let packed = pack_rows(&columns)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), packed),
        )]))
    }
}

/// [`OpPackRows`]'s words: the row count, then each row. An internal error on columns of different
/// lengths.
fn pack_rows(columns: &[(BufferData, EncodedField)]) -> Result<Vec<u32>> {
    let row_count = columns.first().map_or(0, |(column, _)| column.capacity());
    if let Some((column, _)) = (columns.iter()).find(|(column, _)| column.capacity() != row_count) {
        return Err(internal_error!(
            "a Table's columns of {row_count} and {} rows",
            column.capacity()
        ));
    }
    let count = u32::try_from(row_count)
        .with_internal_context(|| format!("a Table of {row_count} rows packed for a shader"))?;
    let values = (columns.iter())
        .map(|(column, _)| column.element_values())
        .collect::<Result<Vec<_>>>()?;
    let mut bytes = Vec::from(bytemuck::bytes_of(&count));
    for row in 0..row_count {
        for ((_, packed), values) in columns.iter().zip(&values) {
            let value = values
                .get(row)
                .with_internal_context(|| format!("row {row} of {row_count}"))?;
            write_encoded_bytes(value.into(), packed, Narrowing::Clamp, &mut bytes)?;
        }
    }
    Ok(bytemuck::pod_collect_to_vec(&bytes))
}

impl OpTraits for OpPackRows {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The count first, then each row's members, each in its own encoding: an option as its
    /// number, an `i32`.
    #[test]
    fn each_row_follows_the_count() {
        let positions = BufferData::from_cpu(Key::of(&0), vec![0.0_f64, 1.0]);
        let options = BufferData::from_cpu(Key::of(&1), vec![2_i64, 0]);
        let packed = pack_rows(&[
            (positions, EncodedField::new(Stored::NUMBER_F32).unwrap()),
            (options, EncodedField::new(Stored::INTEGER_I32).unwrap()),
        ])
        .unwrap();
        assert_eq!(
            packed,
            [2, 0.0_f32.to_bits(), 2, 1.0_f32.to_bits(), 0],
            "the count, then (position, option) per row"
        );
        assert_eq!(pack_rows(&[]).unwrap(), [0]);
    }

    /// The packed words of one colour key, its cell sRGB, straight, in [0, 1]
    /// (`LeafType::column_storage`), packed as its reader declares it reads it, `read_as`.
    fn packed_colour_key(cell: [f64; 4], read_as: slots::Encoding) -> Vec<f32> {
        let leaf = slots::LeafType::single(slots::ValueType::Color).with_alpha_if(true);
        assert_eq!(
            leaf.column_storage().unwrap(),
            Held::Stored(Stored::SRGB_F64_STRAIGHT)
        );
        let colours =
            BufferData::from_cpu(Key::of(&0), vec![crate::buffer_data::StraightSrgbF64(cell)]);
        let packed = pack_rows(&[(
            colours,
            EncodedField::new(Stored::of_shader_encoding(read_as).unwrap()).unwrap(),
        )])
        .unwrap();
        assert_eq!(packed[0], 1);
        packed[1..]
            .iter()
            .map(|word| f32::from_bits(*word))
            .collect()
    }

    fn assert_near(packed: &[f32], expected: [f32; 4]) {
        for (packed, expected) in packed.iter().zip(expected) {
            assert!((packed - expected).abs() < 1e-5, "{packed} != {expected}");
        }
    }

    #[test]
    fn a_colour_key_packs_from_its_cell_s_srgb_into_linear_light() {
        let linear = slots::Encoding::color(
            slots::ColorSpace::LinearSrgb {
                range: slots::ColorRange::Overshoot,
            },
            slots::AlphaEncoding::Premultiplied,
        );
        let packed = packed_colour_key([0.5, 1.0, 0.0, 0.5], linear);
        assert_near(&packed, [srgb_channel_to_linear(0.5) * 0.5, 0.5, 0.0, 0.5]);
    }

    /// Read in Oklab, premultiplied, a key is packed so: white's lightness 1 and no chroma, scaled
    /// by its alpha.
    #[test]
    fn a_colour_key_packs_into_oklab() {
        let oklab = slots::Encoding::color(
            slots::ColorSpace::Oklab,
            slots::AlphaEncoding::Premultiplied,
        );
        let packed = packed_colour_key([1.0, 1.0, 1.0, 0.5], oklab);
        assert_near(&packed, [0.5, 0.0, 0.0, 0.5]);
    }
}
