use crate::operations::gpu::{EncodedField, write_encoded_bytes};
use crate::prelude::*;
use slots::{CodeEncoding, Narrowing};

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
    /// The `ColorSpace` option a column packed in a space known only at runtime is packed in:
    /// packed again when it changes.
    pub space: Option<InputPin<DtyEnum>>,
}

/// A column of a Table, and the encoding it is packed in, in the format a shader holds it in
/// (`Stored::of_shader_encoding`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct PackedColumn {
    pub column: InputPin<DtyAnyBuffer>,
    pub packed: CodeEncoding,
}

impl Execute for OpPackRows {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let space = (self.space.as_ref())
            .map(|space| ctx.resolve(space))
            .transpose()?
            .and_then(|space| space.as_int());
        let columns = (self.columns.iter())
            .map(|packed| {
                Ok((
                    ctx.resolve(&packed.column)?,
                    packed_in(&packed.packed, space)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let packed = pack_rows(&columns)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), packed),
        )]))
    }
}

/// The field a column packed in `packed` is written as, a colour in a space known only at runtime
/// in the one of the `ColorSpace` option numbered `space`.
fn packed_in(packed: &CodeEncoding, space: Option<i64>) -> Result<EncodedField> {
    let encoding = match packed {
        CodeEncoding::Fixed(encoding) => *encoding,
        CodeEncoding::ColorSpaceAtRuntime { .. } => space
            .and_then(|space| packed.in_option(space))
            .with_internal_context(|| {
                format!("a column packed in the space of option {space:?}")
            })?,
    };
    EncodedField::new(Stored::of_shader_encoding(encoding)?)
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
    use crate::buffer_data::StraightSrgbF64;
    use slots::{
        AlphaEncoding, ColorRange, ColorSpace, ColorSpaceId, Encoding, LeafType, ValueType,
    };
    use strum::IntoEnumIterator;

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
    fn packed_colour_key(cell: [f64; 4], read_as: CodeEncoding, space: Option<i64>) -> Vec<f32> {
        let leaf = LeafType::single(ValueType::Color).with_alpha_if(true);
        assert_eq!(
            leaf.column_storage().unwrap(),
            Held::Stored(Stored::SRGB_F64_STRAIGHT)
        );
        let colours = BufferData::from_cpu(Key::of(&0), vec![StraightSrgbF64(cell)]);
        let packed = pack_rows(&[(colours, packed_in(&read_as, space).unwrap())]).unwrap();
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
        let linear = Encoding::color(
            ColorSpace::LinearSrgb {
                range: ColorRange::Overshoot,
            },
            AlphaEncoding::Premultiplied,
        );
        let packed = packed_colour_key([0.5, 1.0, 0.0, 0.5], linear.into(), None);
        assert_near(&packed, [srgb_channel_to_linear(0.5) * 0.5, 0.5, 0.0, 0.5]);
    }

    /// Read in Oklab, premultiplied, a key is packed so: white's lightness 1 and no chroma, scaled
    /// by its alpha.
    #[test]
    fn a_colour_key_packs_into_oklab() {
        let oklab = Encoding::color(ColorSpace::Oklab, AlphaEncoding::Premultiplied);
        let packed = packed_colour_key([1.0, 1.0, 1.0, 0.5], oklab.into(), None);
        assert_near(&packed, [0.5, 0.0, 0.0, 0.5]);
    }

    /// A key read in a space chosen at runtime is packed in the space of the option chosen, the
    /// options numbered as the `ColorSpace` Enum orders them.
    #[test]
    fn a_colour_key_packs_into_the_space_chosen_at_runtime() {
        let oklab = ColorSpaceId::iter()
            .position(|space| space == ColorSpaceId::Oklab)
            .unwrap();
        let runtime = CodeEncoding::ColorSpaceAtRuntime {
            alpha: AlphaEncoding::Premultiplied,
        };
        let packed = packed_colour_key(
            [1.0, 1.0, 1.0, 0.5],
            runtime,
            Some(i64::try_from(oklab).unwrap()),
        );
        assert_near(&packed, [0.5, 0.0, 0.0, 0.5]);
        assert!(packed_in(&runtime, None).is_err());
    }
}
