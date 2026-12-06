use crate::operations::gpu::write_encoded_bytes;
use crate::prelude::*;
use slots::Narrowing;
use slots::prelude::{NumberValue, Value};

/// The rows of a Table's columns packed into one buffer of 32-bit floats, as a shader reads a
/// Table through a single storage binding: the row count first, then each row's members one after
/// the other, each in its encoding of `encodings` (a colour converted from the colour value
/// its cell holds into the encoding it is packed in, an option as its number), `columns[i]` in `encodings[i]`. The rows are sorted by `columns[sorted_by]` when it
/// is set, stably - a KeyframeTable's keys by their position, whatever order the user wrote them
/// in. Recomputed only when a column changes - for an authored table, when its version does.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPackRows {
    pub columns: Vec<InputPin<DtyAnyBuffer>>,
    pub encodings: Vec<Encoding>,
    pub sorted_by: Option<usize>,
}

impl Execute for OpPackRows {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        if self.columns.len() != self.encodings.len() {
            return Err(internal_error!(
                "{} columns packed in {} encodings",
                self.columns.len(),
                self.encodings.len()
            ));
        }
        let columns = (self.columns.iter())
            .map(|column| ctx.resolve(column))
            .collect::<Result<Vec<_>>>()?;
        let row_count = columns.first().map_or(0, BufferData::capacity);
        if let Some(column) = columns.iter().find(|column| column.capacity() != row_count) {
            return Err(internal_error!(
                "a Table's columns of {row_count} and {} rows",
                column.capacity()
            ));
        }
        let packed = pack_rows(&columns, &self.encodings, self.sorted_by, row_count)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), packed),
        )]))
    }
}

/// [`OpPackRows`]'s floats: the row count, then each row.
fn pack_rows(
    columns: &[BufferData],
    encodings: &[Encoding],
    sorted_by: Option<usize>,
    row_count: usize,
) -> Result<Vec<f32>> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a row count past 2^24 is not a Table a shader reads"
    )]
    let mut bytes = Vec::from(bytemuck::bytes_of(&(row_count as f32)));
    for row in row_order(columns, sorted_by, row_count)? {
        for (column, encoding) in columns.iter().zip(encodings) {
            let value = packed_value(column.element_value(row)?, encoding);
            write_encoded_bytes((&value).into(), encoding, Narrowing::Clamp, &mut bytes)?;
        }
    }
    Ok(bytemuck::pod_collect_to_vec(&bytes))
}

/// `value` as it is packed in `encoding`: an option, which its column stores as its number (an
/// `Integer`), packed as a `Number` - the buffer holds floats only, so a shader reads its number
/// as one (`table_member_shader_encoding`).
fn packed_value(value: Value, encoding: &Encoding) -> Value {
    match (value, encoding) {
        #[expect(clippy::cast_precision_loss, reason = "an option's number is small")]
        (Value::Integer(number), Encoding::Number(_)) => {
            Value::Number(NumberValue(number.0 as f64))
        }
        (value, _) => value,
    }
}

/// The rows in the order they are packed: by their number in `columns[sorted_by]`, stably -
/// sorted here rather than kept sorted in the document (`323-Keyframes.md`).
fn row_order(
    columns: &[BufferData],
    sorted_by: Option<usize>,
    row_count: usize,
) -> Result<Vec<usize>> {
    let Some(sorted_by) = sorted_by else {
        return Ok((0..row_count).collect());
    };
    let column = (columns.get(sorted_by))
        .with_internal_context(|| format!("no column {sorted_by} to sort the rows by"))?;
    let mut keys = (0..row_count)
        .map(|row| match column.element_value(row)? {
            Value::Number(number) => Ok((number.0, row)),
            value => Err(internal_error!("rows sorted by a {value:?}, not a number")),
        })
        .collect::<Result<Vec<_>>>()?;
    keys.sort_by(|(left, _), (right, _)| left.total_cmp(right));
    Ok(keys.into_iter().map(|(_, row)| row).collect())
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

    /// The count first, then each row's members, a colour linear and premultiplied.
    #[test]
    fn each_row_follows_the_count() {
        let positions = BufferData::from_cpu(Key::of(&0), vec![0.0_f64, 1.0]);
        let options = BufferData::from_cpu(Key::of(&1), vec![2_i64, 0]);
        let packed = pack_rows(
            &[positions, options],
            &[
                Encoding::Number(FloatWidth::F32),
                Encoding::Number(FloatWidth::F32),
            ],
            None,
            2,
        )
        .unwrap();
        assert_eq!(packed, [2.0, 0.0, 2.0, 1.0, 0.0]);
        assert_eq!(pack_rows(&[], &[], None, 0).unwrap(), [0.0]);
    }

    /// A colour key's cell is sRGB, straight, in [0, 1] (`LeafType::column_encoding`); it is packed
    /// as a shader reads it (`slots::table_member_shader_encoding`): linear, premultiplied.
    #[test]
    fn a_colour_key_packs_from_its_cell_s_srgb_into_linear_light() {
        let leaf = slots::LeafType::single(slots::ValueType::Color).with_alpha_if(true);
        assert_eq!(leaf.column_encoding().unwrap(), Encoding::SRGB_F64_STRAIGHT);
        let colours = BufferData::from_cpu(
            Key::of(&0),
            vec![crate::buffer_data::StraightSrgbF64([0.5, 1.0, 0.0, 0.5])],
        );
        let shader_encoding = slots::table_member_shader_encoding(&leaf).unwrap();
        let packed = pack_rows(&[colours], &[shader_encoding], None, 1).unwrap();
        let linear = slots::ColorSpace::Srgb.channel_to_linear(0.5);
        let expected = [1.0, linear * 0.5, 0.5, 0.0, 0.5];
        for (packed, expected) in packed.iter().zip(expected) {
            assert!((packed - expected).abs() < 1e-6, "{packed} != {expected}");
        }
    }

    /// Keys written in any order are packed sorted by their position, two at one position in the
    /// order they were written.
    #[test]
    fn rows_pack_sorted_by_their_column_stably() {
        let positions = BufferData::from_cpu(Key::of(&0), vec![0.5_f64, 0.0, 0.5, -1.0]);
        let values = BufferData::from_cpu(Key::of(&1), vec![1.0_f64, 2.0, 3.0, 4.0]);
        let number = Encoding::Number(FloatWidth::F32);
        let packed = pack_rows(&[positions, values], &[number, number], Some(0), 4).unwrap();
        assert_eq!(packed, [4.0, -1.0, 4.0, 0.0, 2.0, 0.5, 1.0, 0.5, 3.0]);
    }
}
